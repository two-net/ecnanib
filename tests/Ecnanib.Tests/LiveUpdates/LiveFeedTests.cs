using System.Security.Claims;
using System.Text.Json;
using Ecnanib.Accounts;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.Logging;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Layout;
using Ecnanib.WebUi.Live;
using Ecnanib.WebUi.Pages;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.AspNetCore.Http;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.LiveUpdates;

/// <summary>
/// Agent status, positions, prices, and cycle progress update in the UI within 2 seconds,
/// without a manual refresh (FR-NTF-2), and a user receives updates only for their own agents.
/// The feed of a page follows the signals of the user of its connection: it writes the parts of
/// the page that tick, has the page ask for itself again when something that it shows changed,
/// when a price that it values at moved, or when its time has come by the clock, and stops when
/// the session of the connection has ended. See docs/live-updates.md.
/// </summary>
/// <remarks>
/// The page is a stand-in, which keeps what its feed asked of it: no browser is needed to see
/// what a feed does. The clock is the test's, with the timers that run on it. A test waits for
/// a feed to have taken a signal by raising one more, of a step of a cycle, which the feed
/// answers by writing its parts: a feed does one thing after the other.
/// </remarks>
public class LiveFeedTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);
    private static readonly LivePrice BitcoinMark = new(Market.Futures, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.Mark);

    [Fact]
    public async Task When_something_that_a_page_follows_changes_the_page_asks_for_itself_again_a_moment_later()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage("/agents");

        // Two minutes after its user last did anything.
        feeding.Clock.Advance(TimeSpan.FromMinutes(2));

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent, LiveSubject.Holdings], LiveShows.Cycle);
        feed.Follow();

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
        await TakenAsync(feeding, ada.User, agent, page);

        // Not at once: what else changes in that moment is on the same page.
        Assert.Equal(0, page.Asked);

        feeding.Clock.Advance(LiveFeed.AsksAfter - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(0, page.Asked);

        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again");

        // Well within the two seconds, and with nothing that its user did.
        Assert.True(LiveFeed.AsksAfter < TimeSpan.FromSeconds(1));
        Assert.Equal(0, page.Left);
        Assert.Null(page.Failed);

        // The request that the page makes then is its own, and no activity of its user: the
        // feed said so to Accounts. The same request once more is one that nobody announced.
        await ada.Browser.AskAgainAsync(page.Address);
        Assert.Equal(Feeding.Morning, Assert.Single(StoredSession.All(feeding.Application.Database)).LastActiveAt);

        await ada.Browser.AskAgainAsync(page.Address);
        Assert.Equal(feeding.Clock.GetUtcNow(), Assert.Single(StoredSession.All(feeding.Application.Database)).LastActiveAt);
    }

    [Fact]
    public async Task A_burst_of_changes_is_one_request_and_a_page_asks_at_most_once_a_second()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent, LiveSubject.Holdings], LiveShows.Cycle);
        feed.Follow();

        // An order is executed: its row, its position, and the state of its agent change at once.
        for (var change = 0; change < 5; change++)
        {
            feeding.Signals.Raise(ada.User.Id, agent, change % 2 == 0 ? LiveSubject.Holdings : LiveSubject.Agent);
        }

        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again, once");

        // What changes right after is not asked for at once: a page asks at most once a second.
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Holdings);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Holdings);
        await TakenAsync(feeding, ada.User, agent, page);

        feeding.Clock.Advance(LiveFeed.AsksAtMostEvery - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(1, page.Asked);

        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await Wait.UntilAsync(() => page.Asked == 2, "the page to ask for itself again, a second after it last did");

        // So a change shows within two seconds, however many came before it.
        Assert.True(LiveFeed.AsksAtMostEvery + LiveFeed.AsksAfter < TimeSpan.FromSeconds(2));

        // With nothing more to show, it asks for nothing more.
        feeding.Clock.Advance(TimeSpan.FromSeconds(30));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(2, page.Asked);
    }

    [Fact]
    public async Task A_page_is_told_nothing_of_another_user_of_another_agent_or_of_what_it_does_not_follow()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var (agent, another, hers) = (Guid.NewGuid(), Guid.NewGuid(), Guid.NewGuid());
        var page = new StandInPage();
        var ofGrace = new StandInPage();

        feeding.Progress.Runs(grace.User.Id, hers, Feeding.Cycle(CycleStep.DataPackage));
        feeding.Progress.Runs(ada.User.Id, another, Feeding.Cycle(CycleStep.DataPackage));

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle);
        await using var hersFeed = feeding.Open(grace.Connection, ofGrace, hers, [LiveSubject.Agent], LiveShows.Cycle);
        feed.Follow();
        hersFeed.Follow();

        // An agent of Grace changes, and a cycle of it moves on: her page shows it.
        feeding.Signals.Raise(grace.User.Id, hers, LiveSubject.Agent);
        feeding.Signals.Raise(grace.User.Id, hers, LiveSubject.CycleStep);
        await Wait.UntilAsync(() => ofGrace.Shown == 1, "the page of Grace to show the cycle of her agent");

        // Another agent of Ada changes, and a cycle of it moves on. And something changes that
        // the page does not ask for itself again on.
        feeding.Signals.Raise(ada.User.Id, another, LiveSubject.Agent);
        feeding.Signals.Raise(ada.User.Id, another, LiveSubject.CycleStep);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Holdings);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Cycle);
        feeding.Signals.Raise(ada.User.Id, agentId: null, LiveSubject.Notification);

        // The page of Ada has taken all of it, and was asked for nothing: it wrote its parts
        // twice, for the two signals that this test waits by.
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal((2, 0), (page.Shown, page.Asked));
        Assert.Empty(feed.State.Cycles);

        // What it shows it asks for by owner: the cycle of the agent of Grace is on her page alone.
        Assert.Equal(CycleStep.DataPackage, Assert.Single(hersFeed.State.Cycles).Steps[^1].Step);

        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => ofGrace.Asked == 1, "the page of Grace to ask for itself again");
        Assert.Equal(0, page.Asked);

        // Its own agent changes: now it asks.
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page of Ada to ask for itself again");
        Assert.Equal(1, ofGrace.Asked);
    }

    [Fact]
    public async Task A_page_of_every_agent_of_its_user_follows_each_of_them_and_a_change_that_names_no_agent()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var page = new StandInPage();

        // The list of the agents: it is of no one agent.
        await using var feed = feeding.Open(ada.Connection, page, agentId: null, [LiveSubject.Agent, LiveSubject.Notification]);
        feed.Follow();

        feeding.Signals.Raise(ada.User.Id, Guid.NewGuid(), LiveSubject.Agent);
        await AsksAsync(feeding, page, 1);

        feeding.Clock.Advance(LiveFeed.AsksAtMostEvery);
        feeding.Signals.Raise(ada.User.Id, Guid.NewGuid(), LiveSubject.Agent);
        await AsksAsync(feeding, page, 2);

        // A notification about no agent, such as that of a key.
        feeding.Clock.Advance(LiveFeed.AsksAtMostEvery);
        feeding.Signals.Raise(ada.User.Id, agentId: null, LiveSubject.Notification);
        await AsksAsync(feeding, page, 3);
    }

    [Fact]
    public async Task The_steps_of_a_cycle_are_written_to_the_page_as_the_cycle_comes_to_them_and_the_page_asks_for_nothing()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage("/agents/an-agent/test-cycle");

        // The page that runs a test cycle: its form waits, so it asks for itself again on nothing.
        await using var feed = feeding.Open(ada.Connection, page, agent, follows: [], LiveShows.Cycle);

        // As the page is written, no cycle of the agent runs.
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        Assert.Empty(feed.State.Cycles);

        feed.Follow();

        var steps = new List<CycleStep>();

        foreach (var step in new[] { CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.Recording })
        {
            steps.Add(step);
            feeding.Progress.Runs(ada.User.Id, agent, Feeding.Cycle([.. steps]));
            feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);

            await Wait.UntilAsync(() => page.Shown == steps.Count, $"the page to show the step {step}");

            Assert.Equal(steps, Assert.Single(feed.State.Cycles).Steps.Select(reached => reached.Step));
        }

        // The cycle has ended, and is recorded: it runs no longer.
        feeding.Progress.Runs(ada.User.Id, agent);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Cycle);

        await Wait.UntilAsync(() => page.Shown == 5, "the page to show that no cycle runs");
        Assert.Empty(feed.State.Cycles);

        // Each step reached the page over its connection, at once, and nothing was asked for.
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(0, page.Asked);
    }

    [Fact]
    public async Task A_cycle_that_has_ended_is_shown_on_the_screen_of_its_agent_for_a_moment_and_then_the_page_shows_that_the_team_is_at_rest()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage("/agents/an-agent/state");

        // The screen of an agent, which shows its team at work (FR-ANI-1).
        await using var feed = feeding.Open(ada.Connection, page, agent, follows: [], LiveShows.Cycle | LiveShows.Team);

        await feed.ReadAsync(TestContext.Current.CancellationToken);
        feed.Follow();

        // A cycle of the agent runs: one analyst works, and the other is done.
        var cycle = Feeding.Cycle(CycleStep.DataPackage, CycleStep.Analysts) with { Roles = Feeding.Roles(RoleState.Working, RoleState.Done) };

        feeding.Progress.Runs(ada.User.Id, agent, cycle);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);

        await Wait.UntilAsync(() => page.Shown == 1, "the page to show what the roles do");
        Assert.Equal(
            [RoleState.Working, RoleState.Done, RoleState.Waiting, RoleState.Waiting],
            Assert.Single(feed.State.Cycles).Roles.Select(role => role.State));

        // It ends, and is kept for a moment, with how each role ended: the page shows that.
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            cycle with { Roles = Feeding.Roles(RoleState.Done, RoleState.Done, RoleState.Failed), EndedAt = Feeding.Morning });
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);

        await Wait.UntilAsync(() => page.Shown == 2, "the page to show the cycle as it has ended");

        var ended = Assert.Single(feed.State.Cycles);

        Assert.Equal(Feeding.Morning, ended.EndedAt);
        Assert.Equal(RoleState.Failed, ended.Roles[2].State);

        // Nothing says when the moment is over, so the feed reads the cycles again then, by
        // its own clock, and not before: to the last of the moment the page shows the cycle.
        feeding.Clock.Advance(RunningCycle.KeptAfterEnd - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal(3, page.Shown);
        Assert.Single(feed.State.Cycles);

        // The moment is over: the page shows that the team is at rest. What still says the
        // cycle is asked no further: the feed leaves it out by the time that it is.
        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));

        await Wait.UntilAsync(() => page.Shown == 4, "the page to show that its team is at rest");
        Assert.Empty(feed.State.Cycles);

        // And it reads them once: nothing is left to wait for, and the page asked for nothing.
        feeding.Clock.Advance(RunningCycle.KeptAfterEnd);
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal(5, page.Shown);
        Assert.Equal(0, page.Asked);
    }

    [Fact]
    public async Task A_cycle_that_had_ended_as_the_page_was_written_is_shown_until_its_moment_is_over()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage("/agents/an-agent/state");

        // The cycle ended two seconds before the page was asked for, and nothing more is said
        // of it: no signal comes.
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            Feeding.Cycle(CycleStep.Recording) with { Roles = Feeding.Roles(RoleState.Done, RoleState.Done, RoleState.Done), EndedAt = Feeding.Morning });
        feeding.Clock.Advance(TimeSpan.FromSeconds(2));

        await using var feed = feeding.Open(ada.Connection, page, agent, follows: [], LiveShows.Cycle | LiveShows.Team);

        // The page is written with it, and its connection is made.
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        Assert.NotNull(Assert.Single(feed.State.Cycles).EndedAt);

        feed.Follow();
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal(1, page.Shown);
        Assert.Single(feed.State.Cycles);

        // The rest of its moment, which began when the cycle ended, and not when the page came.
        feeding.Clock.Advance(RunningCycle.KeptAfterEnd - TimeSpan.FromSeconds(2));

        await Wait.UntilAsync(() => page.Shown == 2, "the page to show that its team is at rest");
        Assert.Empty(feed.State.Cycles);
    }

    [Fact]
    public async Task A_page_that_does_not_show_the_team_at_work_is_told_no_cycle_that_has_ended()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage("/agents/an-agent/cycles");

        // The list of the cycles of an agent: it shows the cycles that run, as steps.
        await using var feed = feeding.Open(ada.Connection, page, agent, follows: [], LiveShows.Cycle);

        var cycle = Feeding.Cycle(CycleStep.DataPackage);

        feeding.Progress.Runs(ada.User.Id, agent, cycle);
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        feed.Follow();

        Assert.Single(feed.State.Cycles);

        // The cycle ends, beside one that still runs: the page is told the one that runs.
        var another = Feeding.Cycle(CycleStep.Analysts) with { Kind = CycleKind.Test };

        feeding.Progress.Runs(ada.User.Id, agent, cycle with { EndedAt = Feeding.Morning }, another);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);

        await Wait.UntilAsync(() => page.Shown == 1, "the page to show the cycles that run");
        Assert.Equal(another.CycleId, Assert.Single(feed.State.Cycles).CycleId);

        // And it waits for no moment to be over: it reads nothing again by itself.
        feeding.Clock.Advance(RunningCycle.KeptAfterEnd);
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal(2, page.Shown);
    }

    [Fact]
    public async Task The_position_of_an_agent_and_its_price_are_written_to_the_page_as_they_change()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var position = await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, closed: false);
        var page = new StandInPage();

        await feeding.Signals.ListensAsync();

        // A price that the watch has is on the page as it is written, with no read of Binance.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Holdings], LiveShows.Position);
        await feed.ReadAsync(TestContext.Current.CancellationToken);

        Assert.Equal((0.01m, 100_000m, Bitcoin, 100_250m), (feed.State.Position!.Quantity, feed.State.Position.EntryPrice, feed.State.Followed, feed.State.Price!.Price));
        Assert.Empty(feeding.Prices.Followed);

        // Once the connection is made, the price is followed, and each one that is read is written.
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1 && page.Shown == 1, "the feed to follow the price of the position");
        Assert.Equal([Bitcoin], feeding.Prices.Followed);

        var shown = page.Shown;

        for (var second = 1; second <= 3; second++)
        {
            feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m + (second * 10m), Feeding.Morning.AddSeconds(second)));
            await Wait.UntilAsync(() => page.Shown == shown + second, $"the page to show the price of second {second}");

            Assert.Equal(100_250m + (second * 10m), feed.State.Price!.Price);
            Assert.Equal(2.5m + (second * 0.1m), feed.State.Position!.UnrealizedAt(feed.State.Price.Price));
        }

        // The position is reduced, as the database says, whatever wrote it. The page shows what
        // the agent holds now, and asks for itself again, for what else of it follows from that.
        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        {
            await context.Set<Position>()
                .Where(held => held.Id == position)
                .ExecuteUpdateAsync(row => row.SetProperty(held => held.Quantity, 0.004m), TestContext.Current.CancellationToken);
        }

        await Wait.UntilAsync(() => feed.State.Position?.Quantity == 0.004m, "the page to show what the position holds now");
        await AsksAsync(feeding, page, 1);

        // It is closed. The agent holds nothing, and the price of its symbol is followed on.
        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        {
            await context.Set<Position>()
                .Where(held => held.Id == position)
                .ExecuteUpdateAsync(row => row.SetProperty(held => held.ClosedAt, (DateTimeOffset?)Feeding.Morning), TestContext.Current.CancellationToken);
        }

        await Wait.UntilAsync(() => feed.State.Position is null, "the page to show that the agent holds nothing");

        Assert.Equal((Bitcoin, 100_280m), (feed.State.Followed, feed.State.Price!.Price));
        Assert.Equal([Bitcoin], feeding.Prices.Followed);

        // A page that is gone follows nothing.
        await feed.DisposeAsync();
        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task A_page_that_values_what_its_user_holds_has_the_prices_of_that_followed_and_asks_for_itself_again_when_each_is_first_read()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var spot = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Spot");
        var futures = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Futures", market: Market.Futures);
        var hers = await application.GiveAgentAsync(grace.User.Id, Feeding.Morning, name: "Hers", symbol: "ETHUSDT");
        var page = new StandInPage("/dashboard");

        await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Idle", symbol: "SOLUSDT");
        await application.GiveTradeAsync(ada.User.Id, spot, Feeding.Morning, closed: false);
        await application.GiveTradeAsync(ada.User.Id, futures, Feeding.Morning, closed: false);
        await application.GiveTradeAsync(grace.User.Id, hers, Feeding.Morning, closed: false);

        // The dashboard: a page of every agent of its user, which values what they hold.
        await using var feed = feeding.Open(ada.Connection, page, shows: LiveShows.Cycle, values: true);

        // As the page is written, nothing is followed: it is written with the prices that the
        // watch has, and asks Binance for none.
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        Assert.Empty(feeding.Prices.Followed);

        // Once its connection is made, the prices of what its user holds are followed: the
        // price that each position is valued at, of the symbols of Ada alone. An agent that
        // holds nothing has no price here, and neither has an agent of Grace.
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 2, "the feed to follow the prices of what its user holds");

        Assert.Equal([Bitcoin, BitcoinMark], feeding.Prices.Followed.OrderBy(price => price.Kind));
        Assert.Equal(0, page.Asked);

        // The first read of a price: the page was written without it, and asks for itself again.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await AsksAsync(feeding, page, 1);

        // The watch reads a price that is followed once a second. Read again and unchanged, it
        // asks for nothing: the page was written with it, and no figure of the page is another
        // for it. What a price that moves has the page do is in the test after this one.
        for (var second = 1; second <= 3; second++)
        {
            feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(second)));
        }

        await TakenAsync(feeding, ada.User, spot, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, spot, page);
        Assert.Equal(1, page.Asked);

        // The other price is read for the first time, and the page asks once more.
        feeding.Prices.Say(BitcoinMark, new WatchedPrice(99_400m, Feeding.Morning.AddSeconds(4)));
        await AsksAsync(feeding, page, 2);

        // Nothing is written over the connection for it, and nothing fails.
        Assert.Null(feed.State.Position);
        Assert.Null(page.Failed);

        // A page that is gone follows nothing.
        await feed.DisposeAsync();
        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task A_page_that_values_what_its_user_holds_asks_for_itself_again_when_a_price_moves_at_most_every_two_seconds_and_not_when_it_is_read_again_unchanged()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var page = new StandInPage("/dashboard");

        await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, closed: false);

        // The dashboard and the list of the agents say what their user is worth now (FR-RPT-1):
        // each values what its user holds at the prices that are followed for it.
        await using var feed = feeding.Open(ada.Connection, page, shows: LiveShows.Cycle, values: true);
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1, "the feed to follow the price of the position");

        // The first read of the price: the page asks for itself again, and is written with it.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again with the price that was first read");

        // Read again and unchanged, second after second, it has the page ask for nothing: the
        // page says that figure already.
        for (var second = 1; second <= 3; second++)
        {
            feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(second)));
        }

        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(10));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(1, page.Asked);

        // The price moves: what the page says its user is worth is no longer so, and the page
        // asks for itself again, a moment later as on any change.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_260m, Feeding.Morning.AddSeconds(14)));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(1, page.Asked);

        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 2, "the page to ask for itself again with the price that moved");

        // A price that moves with every read does not have the page written for every tick:
        // the page asks two seconds after it last did, and not before, however often the price
        // moved meanwhile.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_270m, Feeding.Morning.AddSeconds(15)));
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_280m, Feeding.Morning.AddSeconds(16)));
        await TakenAsync(feeding, ada.User, agent, page);

        feeding.Clock.Advance(LiveFeed.ValuesAtMostEvery - TimeSpan.FromMilliseconds(1));
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_290m, Feeding.Morning.AddSeconds(17)));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(2, page.Asked);

        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await Wait.UntilAsync(() => page.Asked == 3, "the page to ask for itself again, two seconds after it last did");

        // Once, for everything that moved meanwhile: the page that it asked for is written with
        // the price as it is now, and a price that stands asks for nothing more.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_290m, Feeding.Morning.AddSeconds(18)));
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(10));
        await TakenAsync(feeding, ada.User, agent, page);
        Assert.Equal(3, page.Asked);

        // So a figure of now is on the page within two seconds (FR-NTF-2), and a change that
        // the page follows is asked for as before, whatever the prices do: a second after the
        // page last asked.
        Assert.Equal(TimeSpan.FromSeconds(2), LiveFeed.ValuesAtMostEvery);
        Assert.Null(page.Failed);
    }

    [Fact]
    public async Task The_prices_that_are_followed_for_a_page_are_those_of_what_its_user_holds_now()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var spot = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Spot");
        var futures = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Futures", market: Market.Futures);
        var page = new StandInPage("/dashboard");

        var held = await application.GiveTradeAsync(ada.User.Id, spot, Feeding.Morning, closed: false);

        await using var feed = feeding.Open(ada.Connection, page, shows: LiveShows.Cycle, values: true);
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1, "the feed to follow the price of the position");
        Assert.Equal([Bitcoin], feeding.Prices.Followed);

        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await AsksAsync(feeding, page, 1);

        // Another agent opens a position, as the database says, whatever wrote it: its price is
        // followed as well, and the price that is followed already stays as it is.
        await application.GiveTradeAsync(ada.User.Id, futures, Feeding.Morning, closed: false);
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 2, "the feed to follow the price of the new position");

        Assert.Equal([Bitcoin, BitcoinMark], feeding.Prices.Followed.OrderBy(price => price.Kind));

        // Its first read asks, and a read of the one that was read before, which has not moved, does not.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(1)));
        await TakenAsync(feeding, ada.User, spot, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, spot, page);
        Assert.Equal(1, page.Asked);

        feeding.Prices.Say(BitcoinMark, new WatchedPrice(99_400m, Feeding.Morning.AddSeconds(2)));
        await AsksAsync(feeding, page, 2);

        // The first position is closed: its price is let go of, and the other is followed on.
        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        {
            await context.Set<Position>()
                .Where(position => position.Id == held)
                .ExecuteUpdateAsync(row => row.SetProperty(position => position.ClosedAt, (DateTimeOffset?)Feeding.Morning), TestContext.Current.CancellationToken);
        }

        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1, "the feed to let go of the price of the closed position");
        Assert.Equal([BitcoinMark], feeding.Prices.Followed);
    }

    [Fact]
    public async Task The_side_of_the_screen_of_an_agent_follows_the_one_price_of_its_position_and_is_valued_over_its_connection_so_the_page_asks_for_nothing()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Holds");
        var futures = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Futures", market: Market.Futures);
        var page = new StandInPage("/agents/holds/state");

        await application.GiveTradeAsync(ada.User.Id, holds, Feeding.Morning, closed: false);
        await application.GiveTradeAsync(ada.User.Id, futures, Feeding.Morning, closed: false);

        // The part of the screen of one agent that stands beside its records (FR-RPT-2): the
        // position of the agent with what it would make, its equity, and how much of its loss
        // limits is used. The part works each of them out at the price that it is written
        // with, so the page is not asked for again when a price is read.
        await using var feed = feeding.Open(ada.Connection, page, holds, follows: [], LiveShows.Position);

        // As the page is written, nothing is followed.
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        Assert.Empty(feeding.Prices.Followed);

        // Once its connection is made, the price of its own position is followed, once. The
        // price of what another agent of its user holds is not: a price that is followed is
        // read from the exchange once a second.
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1 && page.Shown == 1, "the feed to follow the price of the position");

        Assert.Equal([Bitcoin], feeding.Prices.Followed);

        // Each price that is read is written to the page over its connection, the first as
        // every one after it, with the position that it is valued for.
        for (var second = 0; second <= 3; second++)
        {
            var shown = page.Shown;

            feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m + second, Feeding.Morning.AddSeconds(second)));
            await Wait.UntilAsync(() => page.Shown == shown + 1, $"the page to show the price of second {second}");

            Assert.Equal(100_250m + second, feed.State.Price!.Price);
            Assert.Equal(2.5m + (second * 0.01m), feed.State.Position!.UnrealizedAt(feed.State.Price.Price));
        }

        // And the page asked for nothing: no figure of it waits for a request.
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, holds, page, LiveSubject.Holdings);

        Assert.Equal(0, page.Asked);

        // The price of what the other agent holds is read for someone else: this page is told nothing of it.
        feeding.Prices.Say(BitcoinMark, new WatchedPrice(99_400m, Feeding.Morning.AddSeconds(4)));
        await TakenAsync(feeding, ada.User, holds, page, LiveSubject.Holdings);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, holds, page, LiveSubject.Holdings);

        Assert.Equal(100_253m, feed.State.Price!.Price);
        Assert.Equal(0, page.Asked);
        Assert.Null(page.Failed);

        // A page that is gone follows nothing.
        await feed.DisposeAsync();
        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task The_screen_of_an_agent_that_holds_nothing_asks_for_nothing_when_the_price_of_its_symbol_is_read()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var idle = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Idle");
        var other = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Other", symbol: "ETHUSDT");
        var page = new StandInPage("/agents/idle/state");

        // Another agent of its user holds a position, which is nothing of this page.
        await application.GiveTradeAsync(ada.User.Id, other, Feeding.Morning, closed: false);

        await using var feed = feeding.Open(ada.Connection, page, idle, follows: [], LiveShows.Position);

        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1 && page.Shown == 1, "the feed to follow the price of the symbol of the agent");

        // The price of its symbol is followed, for the position that the agent may come to hold, and no other.
        Assert.Equal([Bitcoin], feeding.Prices.Followed);

        // No figure of an agent that holds nothing is in a price: the price is written to the
        // page, and the page asks for nothing.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await TakenAsync(feeding, ada.User, idle, page, LiveSubject.Holdings);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, idle, page, LiveSubject.Holdings);

        Assert.Null(feed.State.Position);
        Assert.Equal(100_250m, feed.State.Price!.Price);
        Assert.Equal(0, page.Asked);
    }

    [Fact]
    public async Task A_page_of_one_agent_that_values_what_the_agent_holds_follows_the_one_price_of_its_position_and_asks_for_itself_again_when_that_is_first_read_and_when_it_moves()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Holds");
        var futures = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Futures", market: Market.Futures);
        var page = new StandInPage("/agents/holds/state");

        await application.GiveTradeAsync(ada.User.Id, holds, Feeding.Morning, closed: false);
        await application.GiveTradeAsync(ada.User.Id, futures, Feeding.Morning, closed: false);

        // A page of one agent that says a figure of the agent which the page itself works out
        // at a price. The screen of an agent is no such page any more: its side is valued over
        // its connection. The feed holds this for a page that says so.
        await using var feed = feeding.Open(
            ada.Connection, page, holds, [LiveSubject.Holdings], LiveShows.Cycle | LiveShows.Position, values: true);

        // As the page is written, nothing is followed.
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        Assert.Empty(feeding.Prices.Followed);

        // Once its connection is made, the price of its own position is followed, once, and
        // the price of what another agent of its user holds is not.
        feed.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1 && page.Shown == 1, "the feed to follow the price of the position");

        Assert.Equal([Bitcoin], feeding.Prices.Followed);
        Assert.Equal(0, page.Asked);

        // The first read of that price: the page was written without it, and asks for itself
        // again. The price is written to the page over its connection as well.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await AsksAsync(feeding, page, 1);

        Assert.Equal(100_250m, feed.State.Price!.Price);

        // Read again and unchanged, it is written to the page, and asks for nothing.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(1)));
        await TakenAsync(feeding, ada.User, holds, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, holds, page);

        Assert.Equal(1, page.Asked);

        // It moves: the page asks for itself again, as a page of every agent does.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_253m, Feeding.Morning.AddSeconds(6)));
        await AsksAsync(feeding, page, 2);

        Assert.Equal(100_253m, feed.State.Price!.Price);

        // The price of what the other agent holds is read for someone else: this page is told nothing of it.
        feeding.Prices.Say(BitcoinMark, new WatchedPrice(99_400m, Feeding.Morning.AddSeconds(7)));
        await TakenAsync(feeding, ada.User, holds, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, holds, page);

        Assert.Equal(2, page.Asked);
        Assert.Null(page.Failed);

        // A page that is gone follows nothing.
        await feed.DisposeAsync();
        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task A_page_that_reads_something_again_as_time_passes_asks_for_itself_again_each_time_that_its_time_has_come_and_only_while_it_follows()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var anyAgent = Guid.NewGuid();
        var page = new StandInPage(WebUiModule.CatalogPath);
        var every = TimeSpan.FromSeconds(15);

        // A page that shows something which no row of its user says the change of, as how the
        // service stands, or how far a sync of the catalog has come: it follows nothing, and
        // reads that again every fifteen seconds for as long as it is open (FR-NTF-2).
        await using var feed = feeding.Open(ada.Connection, page, shows: LiveShows.Cycle, every: (int)every.TotalSeconds);
        feed.Follow();
        await TakenAsync(feeding, ada.User, anyAgent, page);

        // Not before its time has come: a millisecond before it, the page has asked for nothing.
        feeding.Clock.Advance(every - LiveFeed.AsksAfter - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await TakenAsync(feeding, ada.User, anyAgent, page);

        Assert.Equal(0, page.Asked);

        // Then it asks for itself again as on a signal: a moment later.
        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again when its time has come");

        // And again each time that its time has come, with nothing that anyone did.
        for (var time = 2; time <= 4; time++)
        {
            feeding.Clock.Advance(every - LiveFeed.AsksAfter - TimeSpan.FromMilliseconds(1));
            await TakenAsync(feeding, ada.User, anyAgent, page);

            Assert.Equal(time - 1, page.Asked);

            feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
            await TakenAsync(feeding, ada.User, anyAgent, page);
            feeding.Clock.Advance(LiveFeed.AsksAfter);
            await Wait.UntilAsync(() => page.Asked == time, $"the page to ask for itself again the {time}. time that its time has come");
        }

        // The request that the page makes then is its own, and no activity of its user, as
        // the feed said to Accounts: a page that reads itself again by the clock does not keep
        // the session of a browser alive that nobody sits at (NFR-SEC-1). The same request
        // once more is one that nobody announced.
        await ada.Browser.AskAgainAsync(page.Address);
        Assert.Equal(Feeding.Morning, Assert.Single(StoredSession.All(feeding.Application.Database)).LastActiveAt);

        await ada.Browser.AskAgainAsync(page.Address);
        Assert.Equal(feeding.Clock.GetUtcNow(), Assert.Single(StoredSession.All(feeding.Application.Database)).LastActiveAt);

        // A page whose connection is down is asked nothing, however often its time comes
        // meanwhile, and asks once when the connection is back.
        page.IsConnected = false;
        feeding.Clock.Advance(every * 3);
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await TakenAsync(feeding, ada.User, anyAgent, page);

        Assert.Equal(4, page.Asked);

        page.IsConnected = true;
        feed.Connected();
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 5, "the page to ask for itself again once its connection is back");

        feeding.Clock.Advance(TimeSpan.FromSeconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);

        Assert.Equal(5, page.Asked);

        // A page that is gone reads nothing again.
        await feed.DisposeAsync();
        feeding.Clock.Advance(every * 3);
        await Task.Delay(TimeSpan.FromMilliseconds(200), TestContext.Current.CancellationToken);

        Assert.Equal(5, page.Asked);
        Assert.Null(page.Failed);
    }

    [Fact]
    public async Task No_page_asks_for_itself_again_by_the_clock_oftener_than_every_two_seconds_and_one_that_answers_a_form_does_not_at_all()
    {
        var request = new DefaultHttpContext().Request;
        request.Method = "GET";
        request.Path = "/catalog";

        LiveView Of(TimeSpan? every) =>
            LiveView.Of(request, agentId: null, [], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7, every: every);

        // A page says how often, and the request that writes it takes no time under two
        // seconds: a page that asked oftener would be written all the time.
        Assert.Equal(2, LiveView.SoonestEvery);
        Assert.Throws<ArgumentOutOfRangeException>(() => Of(TimeSpan.FromSeconds(1)));
        Assert.Throws<ArgumentOutOfRangeException>(() => Of(TimeSpan.FromMilliseconds(1999)));
        Assert.Throws<ArgumentOutOfRangeException>(() => Of(TimeSpan.Zero));

        // It travels as whole seconds, and never as fewer than the page said.
        Assert.Equal((2, 3, 15), (Of(TimeSpan.FromSeconds(2)).EverySeconds, Of(TimeSpan.FromMilliseconds(2500)).EverySeconds, Of(TimeSpan.FromSeconds(15)).EverySeconds));

        // A page that says none reads nothing again by the clock, and neither does one that
        // answers a form: what the form answered would be gone from it.
        Assert.Equal(0, Of(null).EverySeconds);

        request.Method = "POST";

        Assert.Equal(0, Of(TimeSpan.FromSeconds(15)).EverySeconds);

        // What a page follows travels to its connection as text. A feed that is handed less
        // than two seconds all the same asks every two seconds, and no oftener.
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var anyAgent = Guid.NewGuid();
        var page = new StandInPage("/catalog");

        await using var feed = feeding.Open(ada.Connection, page, shows: LiveShows.Cycle, every: 1);
        feed.Follow();
        await TakenAsync(feeding, ada.User, anyAgent, page);

        // After one second its time has not come: had it, the page would ask a moment later.
        feeding.Clock.Advance(TimeSpan.FromSeconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(1) - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);

        Assert.Equal(0, page.Asked);

        // After two it has.
        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again after two seconds");

        // And the next time two seconds after that, not one.
        feeding.Clock.Advance(TimeSpan.FromSeconds(2) - LiveFeed.AsksAfter - TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);

        Assert.Equal(1, page.Asked);

        feeding.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await TakenAsync(feeding, ada.User, anyAgent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 2, "the page to ask for itself again after two more seconds");
    }

    [Fact]
    public async Task An_equity_that_is_recorded_has_the_page_of_its_agent_ask_for_itself_again_and_no_page_of_another_agent()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Recorded");
        var other = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Other", symbol: "ETHUSDT");
        var page = new StandInPage("/agents/recorded/state");
        var otherPage = new StandInPage("/agents/other/state");

        // The screens of two agents, each of which shows the equity of its agent over time (FR-RPT-2).
        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Equity], LiveShows.Cycle);
        await using var otherFeed = feeding.Open(ada.Connection, otherPage, other, [LiveSubject.Equity], LiveShows.Cycle);

        feed.Follow();
        otherFeed.Follow();
        await TakenAsync(feeding, ada.User, agent, page);
        await TakenAsync(feeding, ada.User, other, otherPage);

        // The equity of the one agent is recorded, as the database says, whatever wrote it.
        await application.GiveEquityAsync(ada.User.Id, agent, (Feeding.Morning, 1010m));

        await AsksAsync(feeding, page, 1);

        // The page of the other agent is told nothing of it.
        await TakenAsync(feeding, ada.User, other, otherPage);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, other, otherPage);

        Assert.Equal((1, 0), (page.Asked, otherPage.Asked));
    }

    [Fact]
    public async Task No_price_is_followed_for_a_page_that_values_nothing_or_whose_session_has_ended()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var list = new StandInPage("/agents");
        var dashboard = new StandInPage("/dashboard");

        await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, closed: false);

        // The list of the agents follows what changes, and values nothing: no price is read for it.
        await using var plain = feeding.Open(ada.Connection, list, follows: [LiveSubject.Holdings], shows: LiveShows.Cycle);
        plain.Follow();
        await TakenAsync(feeding, ada.User, agent, list);

        Assert.Empty(feeding.Prices.Followed);

        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning));
        await TakenAsync(feeding, ada.User, agent, list);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await TakenAsync(feeding, ada.User, agent, list);
        Assert.Equal(0, list.Asked);

        // The dashboard has it followed, until the session of its connection ends: then nothing
        // of its user is followed any more, and no price is read for a page that nobody may see.
        await using var valuing = feeding.Open(ada.Connection, dashboard, shows: LiveShows.Cycle, values: true);
        valuing.Follow();
        await Wait.UntilAsync(() => feeding.Prices.Followed.Count == 1, "the feed of the dashboard to follow the price");

        await ada.Browser.SignOutAsync();
        await Wait.UntilAsync(() => dashboard.Left == 1 && list.Left == 1, "the browser to be told to load the pages anew");

        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task The_position_of_an_agent_of_another_user_is_written_to_no_page()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, closed: false);
        var page = new StandInPage();

        // Whatever a page of Grace says that it follows: the agent that it names is not hers.
        await using var feed = feeding.Open(grace.Connection, page, agent, [LiveSubject.Holdings], LiveShows.Cycle | LiveShows.Position);
        feeding.Progress.Runs(ada.User.Id, agent, Feeding.Cycle(CycleStep.Analysts));

        await feed.ReadAsync(TestContext.Current.CancellationToken);
        feed.Follow();

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Holdings);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);
        feeding.Signals.Raise(grace.User.Id, agent, LiveSubject.CycleStep);
        await Wait.UntilAsync(() => page.Shown >= 2, "the page of Grace to have written its parts");

        Assert.Null(feed.State.Position);
        Assert.Empty(feed.State.Cycles);
        Assert.Equal(0, page.Asked);
    }

    [Fact]
    public async Task A_session_that_ended_stops_the_feed_and_has_the_browser_load_the_page_anew()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await feeding.Signals.ListensAsync();
        feeding.Progress.Runs(ada.User.Id, agent, Feeding.Cycle(CycleStep.Analysts));

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle);
        await feed.ReadAsync(TestContext.Current.CancellationToken);
        feed.Follow();

        Assert.Single(feed.State.Cycles);

        // Its user signs out, on that browser. The database says that a session ended, and the
        // feed asks whether it was the one of its connection.
        await ada.Browser.SignOutAsync();
        await Wait.UntilAsync(() => page.Left == 1, "the browser to be told to load the page anew");

        // Nothing of its user is on the page any more, and nothing more is written or asked for.
        Assert.Empty(feed.State.Cycles);

        var shown = page.Shown;

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
        feeding.Clock.Advance(TimeSpan.FromMinutes(5));
        await Task.Delay(TimeSpan.FromMilliseconds(200), TestContext.Current.CancellationToken);

        Assert.Equal((shown, 0, 1), (page.Shown, page.Asked, page.Left));
        Assert.Null(page.Failed);
    }

    [Fact]
    public async Task A_session_that_another_browser_of_its_user_ended_stops_no_page_of_this_one()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var page = new StandInPage();

        // The same user, signed in on another browser as well.
        using var elsewhere = feeding.Application.CreateClient();
        await elsewhere.SignInAsync(Ada);

        await feeding.Signals.ListensAsync();

        await using var feed = feeding.Open(ada.Connection, page, agentId: null, [LiveSubject.Agent]);
        feed.Follow();

        await elsewhere.SignOutAsync();

        // The feed heard that a session ended, asked, and found its own standing: it goes on.
        feeding.Signals.Raise(ada.User.Id, Guid.NewGuid(), LiveSubject.Agent);
        await AsksAsync(feeding, page, 1);

        Assert.Equal(0, page.Left);
    }

    [Fact]
    public async Task A_session_that_was_left_alone_for_the_period_ends_for_a_page_that_follows_as_for_any_other()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle);
        feed.Follow();
        await TakenAsync(feeding, ada.User, agent, page);

        // The page is open, and something of its user changes every few minutes: the page asks
        // for itself again each time, and its user does nothing. The file of the tests sets the
        // period of inactivity to 45 minutes.
        for (var minutes = 5; minutes < 45; minutes += 5)
        {
            feeding.Clock.Advance(TimeSpan.FromMinutes(5));
            feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
            await TakenAsync(feeding, ada.User, agent, page);
            feeding.Clock.Advance(LiveFeed.AsksAfter);

            var asks = minutes / 5;
            await Wait.UntilAsync(() => page.Asked == asks, $"the page to ask for itself again after {minutes} minutes");

            await ada.Browser.AskAgainAsync(page.Address);
        }

        // None of it was activity: the session is as its user left it.
        Assert.Equal(Feeding.Morning, Assert.Single(StoredSession.All(feeding.Application.Database)).LastActiveAt);
        Assert.Equal(0, page.Left);

        // The period is over. The feed asks about its session once a minute, and finds that it
        // no longer stands: the browser loads the page anew, which leads to the page that signs in.
        feeding.Clock.Advance(TimeSpan.FromMinutes(6));
        await Wait.UntilAsync(() => page.Left == 1, "the browser to be told to load the page anew");

        Assert.StartsWith(SessionAuthentication.SignInPath, (await ada.Browser.OpenAsync(page.Address)).Address);
    }

    [Fact]
    public async Task Nothing_is_asked_of_a_page_whose_connection_is_down_until_it_is_back()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await feeding.Signals.ListensAsync();

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle);
        feed.Follow();

        // The browser sleeps. The framework keeps the page for it, and what changes meanwhile
        // is owed to it.
        page.IsConnected = false;

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(TimeSpan.FromSeconds(30));
        await TakenAsync(feeding, ada.User, agent, page);

        Assert.Equal(0, page.Asked);

        // It wakes: the page asks for itself again, once.
        page.IsConnected = true;
        feed.Connected();
        await TakenAsync(feeding, ada.User, agent, page);
        feeding.Clock.Advance(LiveFeed.AsksAfter);
        await Wait.UntilAsync(() => page.Asked == 1, "the page to ask for itself again once its connection is back");

        // Its session ends while it sleeps again: the browser is told when it is back, and not before.
        page.IsConnected = false;
        await ada.Browser.SignOutAsync();
        await Task.Delay(TimeSpan.FromMilliseconds(500), TestContext.Current.CancellationToken);

        Assert.Equal(0, page.Left);

        page.IsConnected = true;
        feed.Connected();
        await Wait.UntilAsync(() => page.Left == 1, "the browser to be told to load the page anew once its connection is back");

        Assert.Equal(1, page.Asked);
    }

    [Fact]
    public async Task A_connection_that_is_made_again_for_another_user_or_another_session_stops_the_feed()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var page = new StandInPage();
        var other = new StandInPage();
        var none = new StandInPage();

        await using var feed = feeding.Open(ada.Connection, page, agentId: null, [LiveSubject.Agent]);
        await using var ofOther = feeding.Open(ada.Connection, other, agentId: null, [LiveSubject.Agent]);
        await using var ofNone = feeding.Open(new ClaimsPrincipal(), none, agentId: null, [LiveSubject.Agent]);
        feed.Follow();
        ofOther.Follow();

        // The connection of a page is made again after it was lost, and is signed in again
        // then. The same user with the same session: the feed goes on.
        feed.UserIs(ada.Connection);
        feeding.Signals.Raise(ada.User.Id, Guid.NewGuid(), LiveSubject.Agent);
        await AsksAsync(feeding, page, 1);
        Assert.Equal(0, page.Left);

        // Another user signed in on that browser meanwhile: the feed is of the user that it
        // was opened for, and stops.
        ofOther.UserIs(grace.Connection);
        await Wait.UntilAsync(() => other.Left == 1, "the browser to be told to load the page anew");

        // The same user with another session: it stops as well.
        using var again = feeding.Application.CreateClient();
        await again.SignInAsync(Ada);
        var newer = StoredSession.All(feeding.Application.Database)
            .Single(session => session.UserId == ada.User.Id && session.Id != SignedInUser.SessionIdOf(ada.Connection));

        feed.UserIs(newer.ConnectionOf(ada.User));
        await Wait.UntilAsync(() => page.Left == 1, "the browser to be told to load the page anew");

        // And a connection on which nobody is signed in follows nothing from the start.
        ofNone.Follow();
        await Wait.UntilAsync(() => none.Left == 1, "the browser of nobody to be told to load the page anew");
    }

    [Fact]
    public async Task What_was_missed_has_the_page_ask_for_itself_again_and_its_parts_read_again()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await feeding.Signals.ListensAsync();

        // The page was written before this instance listened: by another instance, or before
        // the connection of the listener was lost for a while.
        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle, since: -1);
        await feed.ReadAsync(TestContext.Current.CancellationToken);

        feeding.Progress.Runs(ada.User.Id, agent, Feeding.Cycle(CycleStep.Strategist));
        feed.Follow();

        await Wait.UntilAsync(() => feed.State.Cycles.Count == 1, "the parts of the page to be read again");
        await AsksAsync(feeding, page, 1);
    }

    [Fact]
    public async Task What_was_heard_between_the_writing_of_a_page_and_its_connection_reaches_the_page()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await feeding.Signals.ListensAsync();

        // The page is written, and its connection is made a moment later: meanwhile its agent changes.
        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent]);
        await feed.ReadAsync(TestContext.Current.CancellationToken);

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);

        feed.Follow();
        await AsksAsync(feeding, page, 1);
    }

    [Fact]
    public async Task A_feed_that_fails_says_so_to_its_page_once_and_stops()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = Guid.NewGuid();
        var page = new StandInPage();

        await using var feed = feeding.Open(ada.Connection, page, agent, [LiveSubject.Agent], LiveShows.Cycle);
        feed.Follow();
        await TakenAsync(feeding, ada.User, agent, page);

        var failure = new InvalidOperationException("The cycles could not be asked for.");
        feeding.Progress.Fails = failure;

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);
        await Wait.UntilAsync(() => page.Failed is not null, "the page to be told that its feed failed");

        Assert.Same(failure, page.Failed);

        // It follows nothing any more: what changes is neither written nor asked for.
        feeding.Progress.Fails = null;

        var shown = page.Shown;

        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.CycleStep);
        feeding.Signals.Raise(ada.User.Id, agent, LiveSubject.Agent);
        feeding.Clock.Advance(TimeSpan.FromSeconds(5));
        await Task.Delay(TimeSpan.FromMilliseconds(200), TestContext.Current.CancellationToken);

        Assert.Equal((shown, 0, 0), (page.Shown, page.Asked, page.Left));
    }

    [Theory]
    [InlineData("GET", true)]
    [InlineData("POST", false)]
    public void A_page_that_answers_a_form_asks_for_itself_again_on_nothing(string method, bool follows)
    {
        var request = new DefaultHttpContext().Request;
        request.Method = method;
        request.Path = "/agents/0191a0c3-6b1c-7c44-9a36-0d4d6a1c2b10/state";
        request.QueryString = new QueryString("?page=2");

        var agent = Guid.NewGuid();
        var view = LiveView.Of(
            request, agent, [LiveSubject.Agent, LiveSubject.Holdings], LiveShows.Cycle | LiveShows.Position, Market.Futures, TradingMode.Live, "SOLUSDT", "USDT", since: 42);

        // What the form answered stays on the page: the page would lose it by asking again.
        Assert.Equal(follows ? [LiveSubject.Agent, LiveSubject.Holdings] : [], view.Follows);

        // A page says so when it values what its user holds, and no other page does. One that
        // answers a form values nothing either: a price that is read would have it ask again.
        Assert.False(view.Values);
        Assert.Equal(
            follows,
            LiveView.Of(request, agentId: null, [LiveSubject.Holdings], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 42, values: true)
                .Values);

        // Its parts are written over its connection all the same, and it says where it is asked for.
        Assert.Equal(
            (agent, LiveShows.Cycle | LiveShows.Position, Market.Futures, TradingMode.Live, "SOLUSDT", "USDT", 42L),
            (view.AgentId!.Value, view.Shows, view.Market!.Value, view.Mode!.Value, view.Symbol, view.QuoteAsset, view.Since));
        Assert.Equal("/agents/0191a0c3-6b1c-7c44-9a36-0d4d6a1c2b10/state?page=2", view.Address);
    }

    [Fact]
    public void What_a_page_follows_travels_to_its_connection_as_text_with_the_team_that_it_shows_at_work()
    {
        var request = new DefaultHttpContext().Request;
        request.Method = "GET";
        request.Path = "/agents/0191a0c3-6b1c-7c44-9a36-0d4d6a1c2b10/state";

        // The screen of an agent hands over its team, each role with its model, and one role
        // that was given none (FR-ANI-1).
        var view = LiveView.Of(
            request,
            Guid.NewGuid(),
            [LiveSubject.Agent],
            LiveShows.Cycle | LiveShows.Team,
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            "USDT",
            since: 7,
            values: true,
            team:
            [
                new LiveRole(Role.MarketAnalyst, "claude-test-model, of Claude"),
                new LiveRole(Role.SentimentAnalyst, "gemini-test-model, of Gemini"),
                new LiveRole(Role.Strategist, Model: null),
                new LiveRole(Role.RiskManager, "grok-test-model, of Grok"),
            ]);

        // The framework writes what a page follows into the page as text, and reads it again
        // as the connection of the page is made: the team is the same on the other side.
        var options = new JsonSerializerOptions(JsonSerializerDefaults.Web);
        var read = JsonSerializer.Deserialize<LiveView>(JsonSerializer.Serialize(view, options), options);

        Assert.NotNull(read);
        Assert.Equal(view.Team, read.Team);
        Assert.Equal((view.AgentId, view.Shows, view.Since, view.Address, view.Values), (read.AgentId, read.Shows, read.Since, read.Address, read.Values));

        // A page that hands over no team has none, as before.
        Assert.Null(LiveView.Of(request, agentId: null, [], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7).Team);
    }

    [Fact]
    public void The_desk_and_the_side_of_the_screen_of_an_agent_travel_to_its_connection_with_what_the_page_follows()
    {
        var request = new DefaultHttpContext().Request;
        request.Method = "GET";
        request.Path = "/agents/0191a0c3-6b1c-7c44-9a36-0d4d6a1c2b10/state";

        var agentId = Guid.NewGuid();

        IReadOnlyList<LiveRole> team =
        [
            new(Role.MarketAnalyst, "Claude Test (claude-test-model)", "claude", "Claude Test (claude-test-model)"),
            new(Role.SentimentAnalyst, Model: null),
            new(Role.Strategist, "gemini-test-model", "gemini", "gemini-test-model"),
            new(Role.RiskManager, "grok-test-model", "grok", "grok-test-model"),
        ];

        // The desk of the agent at rest, with everything that a desk carries: a station in each
        // state, a role without a model, the two stations that are no role, a rule that was
        // kept, one that was not, and one that does not apply, and a ticket with its stamp.
        var rest = new DeskView(
            [
                new DeskStation(Desks.MarketAnalyst, "Market Analyst", StationState.Done, "Bullish, normal volatility.", "claude", "Claude Test"),
                new DeskStation(Desks.SentimentAnalyst, "Sentiment Analyst", StationState.Failed, "No valid result."),
                new DeskStation(Desks.Strategist, "Strategist", StationState.Working, "Calling its model.", "gemini", "gemini-test-model"),
                new DeskStation(Desks.RiskManager, "Risk Manager", StationState.Idle, "Waiting for the plan.", "grok", "grok-test-model"),
                new DeskStation(Desks.RiskGuard, "Risk Guard", StationState.Skipped, "Not asked.", Note: "Fixed rules, not AI"),
                new DeskStation(Desks.Exchange, "Exchange", StationState.Idle, "Nothing to send.", Note: "Binance Futures, Live"),
            ],
            "MA-ST:on SA-ST:on ST-RM:flow RM-RG:idle RG-EX:idle",
            [new DeskRule(true, "The stop-loss is on the losing side."), new DeskRule(false, "The entry is too far."), new DeskRule(null, "No leverage on Spot.")],
            new DeskTicket(
                "0191a0c3",
                Desks.RiskManager,
                "OPEN LONG",
                "BTCUSDT 4H",
                [new DeskCell("Entry", "60,000"), new DeskCell("Stop", "59,000")],
                "Approved",
                Tone.Good,
                Refused: true),
            "With the Risk Manager");

        var desk = new LiveDesk(
            new DeskAgent("BTCUSDT", "BTC", Market.Futures, TradingMode.Live, Timeframe.FourHours, Runs: true), rest, "Vetoed", "Running", "Runner is at work");

        // What the screen read of the agent for the part beside its records: money to the last
        // place, a price, how much of the limits is used, and its figures, one of which leads on.
        var side = new LiveSide(
            "USDT",
            "BTC",
            Market.Futures,
            Capital: 1000m,
            Equity: 991.80000001m,
            PricedAt: 100_250.5m,
            new LossLimitUse(DayStartEquity: 1000m, PeakEquity: 1010.25m, DailyLossPercent: 0.82m, DailyLimitPercent: 5m, DrawdownPercent: 1.8267m, DrawdownLimitPercent: 20m),
            [new SideFigure("Closed trades", "27"), new SideFigure("AI calls, 90 days", "12", "/usage?agent=0191a0c3-6b1c-7c44-9a36-0d4d6a1c2b10")],
            "Risk per trade is 1.5% of equity.");

        // The screen writes them with two of its parts: the desk with the cycles of the agent
        // that run (FR-ANI-1), and the side with its position (FR-RPT-2).
        var shown = LiveView.Of(
            request, agentId, [], LiveShows.Cycle | LiveShows.Team, Market.Futures, TradingMode.Live, "BTCUSDT", "USDT", since: 7, team: team, desk: desk);
        var beside = LiveView.Of(request, agentId, [], LiveShows.Position, Market.Futures, TradingMode.Live, "BTCUSDT", "USDT", since: 7, side: side);

        // The framework writes what a page follows into the page as text, and reads it again
        // as the connection of the page is made: each is the same on the other side, so the
        // part is written over the connection as it was written with the page.
        var options = new JsonSerializerOptions(JsonSerializerDefaults.Web);
        var read = JsonSerializer.Deserialize<LiveView>(JsonSerializer.Serialize(shown, options), options);

        Assert.NotNull(read?.Desk);
        Assert.Null(read.Side);
        Assert.Equal(team, read.Team);
        Assert.Equal(desk.Agent, read.Desk.Agent);
        Assert.Equal((desk.LastOutcome, desk.State, desk.Heading), (read.Desk.LastOutcome, read.Desk.State, read.Desk.Heading));
        Assert.Equal(rest.Stations, read.Desk.Rest.Stations);
        Assert.Equal(rest.Rules, read.Desk.Rest.Rules);
        Assert.Equal((rest.Wires, rest.Dock), (read.Desk.Rest.Wires, read.Desk.Rest.Dock));

        var ticket = Assert.IsType<DeskTicket>(read.Desk.Rest.Ticket);

        Assert.Equal(
            (rest.Ticket!.Id, rest.Ticket.At, rest.Ticket.Action, rest.Ticket.Tag, rest.Ticket.Stamp, rest.Ticket.StampTone, rest.Ticket.Refused),
            (ticket.Id, ticket.At, ticket.Action, ticket.Tag, ticket.Stamp, ticket.StampTone, ticket.Refused));
        Assert.Equal(rest.Ticket.Cells, ticket.Cells);

        read = JsonSerializer.Deserialize<LiveView>(JsonSerializer.Serialize(beside, options), options);

        Assert.NotNull(read?.Side);
        Assert.Null(read.Desk);
        Assert.Equal(
            (side.Asset, side.BaseAsset, side.Market, side.Capital, side.Equity, side.PricedAt, side.Limits, side.LimitsNote),
            (read.Side.Asset, read.Side.BaseAsset, read.Side.Market, read.Side.Capital, read.Side.Equity, read.Side.PricedAt, read.Side.Limits, read.Side.LimitsNote));
        Assert.Equal(side.Figures, read.Side.Figures);

        // An agent whose equity is not known has a side that says so, and a desk with no cycle
        // on it has no ticket and no outcome: nothing stands in their place on the other side.
        var unknown = LiveView.Of(
            request,
            agentId,
            [],
            LiveShows.Position,
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            "USDT",
            since: 7,
            side: side with { Equity = null, PricedAt = null, Limits = null },
            desk: desk with { Rest = rest with { Ticket = null, Rules = [] }, LastOutcome = null, Heading = null });

        read = JsonSerializer.Deserialize<LiveView>(JsonSerializer.Serialize(unknown, options), options);

        Assert.NotNull(read?.Side);
        Assert.NotNull(read.Desk);
        Assert.Equal((null, null, null), (read.Side.Equity, read.Side.PricedAt, read.Side.Limits));
        Assert.Equal((null, null, null), (read.Desk.Rest.Ticket, read.Desk.LastOutcome, read.Desk.Heading));
        Assert.Empty(read.Desk.Rest.Rules);

        // A page that hands over neither has none.
        var plain = LiveView.Of(request, agentId: null, [], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7);

        Assert.Equal((null, null), (plain.Desk, plain.Side));
    }

    [Fact]
    public void The_time_zone_of_a_page_travels_to_its_connection_so_that_its_parts_say_a_time_as_the_page_does()
    {
        // A page whose device has said a time zone, in the cookie that the server keeps it in
        // (NFR-USA-3). The parts that are written over the connection of the page have no
        // request to ask, so the page says its time zone to them, by its name.
        var zoned = new DefaultHttpContext().Request;
        zoned.Method = "GET";
        zoned.Path = "/dashboard";
        zoned.Headers.Cookie = "__Host-ecnanib-time-zone=Asia%2FKolkata";

        var view = LiveView.Of(zoned, agentId: null, [LiveSubject.Agent], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7);

        Assert.Equal("Asia/Kolkata", view.TimeZone);

        // It is text, which is read again as the same time zone on the other side.
        var options = new JsonSerializerOptions(JsonSerializerDefaults.Web);
        var read = JsonSerializer.Deserialize<LiveView>(JsonSerializer.Serialize(view, options), options);

        Assert.NotNull(read);
        Assert.Equal("Asia/Kolkata", read.TimeZone);

        var moment = new DateTimeOffset(2026, 11, 24, 9, 0, 7, TimeSpan.Zero);

        Assert.Equal("24 November 2026, 14:30:07 UTC+5:30", PageTimes.In(read.TimeZone).AtSecond(moment));

        // A page in UTC says none, and its parts are in UTC: a device that has said no time
        // zone, and one whose cookie names none.
        var plain = new DefaultHttpContext().Request;
        plain.Method = "GET";
        plain.Path = "/dashboard";

        Assert.Null(LiveView.Of(plain, agentId: null, [], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7).TimeZone);

        plain.Headers.Cookie = "__Host-ecnanib-time-zone=..%2Fetc%2Fpasswd";

        Assert.Null(LiveView.Of(plain, agentId: null, [], LiveShows.None, market: null, mode: null, symbol: null, quoteAsset: null, since: 7).TimeZone);
        Assert.Equal("24 November 2026, 09:00:07 UTC", PageTimes.In(null).AtSecond(moment));
    }

    /// <summary>
    /// Waits until a feed has taken every signal that was raised so far: one more is raised, of
    /// a step of a cycle of its agent, which a feed that shows the cycles answers by writing
    /// its parts. A feed that shows the position alone answers one of what its agent holds so.
    /// </summary>
    private static async Task TakenAsync(
        Feeding feeding, StoredUser user, Guid agentId, StandInPage page, LiveSubject answered = LiveSubject.CycleStep)
    {
        var shown = page.Shown;

        feeding.Signals.Raise(user.Id, agentId, answered);

        await Wait.UntilAsync(() => page.Shown > shown, "the feed to take the signals that were raised");
    }

    /// <summary>
    /// Waits until a page has asked for itself again so often, with the clock moved on by the
    /// moment that a feed waits for more signals, again and again: for a test that is not about
    /// when a page asks.
    /// </summary>
    private static Task AsksAsync(Feeding feeding, StandInPage page, int asked) =>
        Wait.UntilAsync(
            () =>
            {
                if (page.Asked < asked)
                {
                    feeding.Clock.Advance(LiveFeed.AsksAfter);
                }

                return page.Asked >= asked;
            },
            $"the page to ask for itself again {asked} times. It did {page.Asked} times");
}
