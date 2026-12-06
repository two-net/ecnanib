using System.Collections;
using System.Reflection;
using System.Text.Json;
using Ecnanib.Experience;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// The strength scores of the platform-wide board: the measure and the strength score of each
/// model in each role (FR-EXP-3, FR-EXP-4), across all users, where at least 5 users and 50
/// samples contribute. It exposes no user identity, balance, or individual trade, and users can
/// opt out of contributing (FR-EXP-10). See "The strength scores of the board" in
/// docs/experience.md.
/// </summary>
/// <remarks>
/// The file of these tests takes 3 users and 6 samples as what must contribute, 4 samples as the
/// minimum sample, and damps by 4, so that a test has enough with a few rows. The numbers of the
/// specification are held by <see cref="BoardSliceTests"/>. The clock stands at the morning of
/// the tests, and everything happened before it.
/// </remarks>
public class BoardStrengthsTests
{
    private const string Claude = StoredAgentRows.TeamModel;
    private const string Gemini = "gemini-test-model";

    private const int MinSamples = 4;
    private const int Damping = 4;

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_board_scores_each_model_in_each_role_from_the_samples_of_all_users_by_the_rules_of_a_users_own_scores()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        var gemini = await application.GiveModelAsync("gemini", Gemini, Morning);
        (Role, Guid)[] team = [(Role.Strategist, gemini), (Role.RiskManager, claude)];

        // Three users with two executed plans each of the same team: those of the first made
        // 2 R each, those of the second lost 1 R each, and those of the third made 1 R each.
        var first = (await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-3), team, resultInR: 2m, first: 1))[0];
        var second = (await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-2), team, resultInR: -1m, first: 2))[0];
        var third = (await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-1), team, resultInR: 1m, first: 3))[0];

        // The Market Analyst of each: right 4 times of 4, 3 times of 4, and once in 4. Two more
        // calls of the first are not scored yet.
        await application.GiveCallsAsync(first.User.Id, first.AgentId, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 4, awaiting: 2);
        await application.GiveCallsAsync(second.User.Id, second.AgentId, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 3, missed: 1);
        await application.GiveCallsAsync(third.User.Id, third.AgentId, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 1, missed: 3);

        // And two plans were vetoed: one that would have lost 1 R, and one that would have made 2 R.
        await application.GiveShadowTradeAsync(first.User.Id, first.AgentId, claude, Morning.AddHours(-40), resultInR: -1m);
        await application.GiveShadowTradeAsync(second.User.Id, second.AgentId, claude, Morning.AddHours(-40), resultInR: 2m);
        await application.GiveShadowTradeAsync(third.User.Id, third.AgentId, claude, Morning.AddHours(-40), open: true);

        var view = await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation);

        // It is the view of a user's own scores: its mode, the minimum sample, and the damping.
        Assert.Equal((TradingMode.Demo, MinSamples, Damping), (view.Mode, view.MinSamples, view.Damping));

        // By provider, by identifier, and then by role: never by score.
        Assert.Equal(
            [
                (Claude, Role.MarketAnalyst, Market.Spot, Timeframe.OneHour, 12),
                (Claude, Role.RiskManager, Market.Spot, Timeframe.OneHour, 8),
                (Gemini, Role.Strategist, Market.Spot, Timeframe.OneHour, 6),
            ],
            view.Slices.Select(slice => (slice.Model.Identifier, slice.Role, slice.Market, slice.Timeframe, slice.Measure.Samples)));

        var (analyst, riskManager, strategist) = (view.Slices[0], view.Slices[1], view.Slices[2]);

        // The measures are those of FR-EXP-3, of the samples of all three: 8 of 12 calls
        // matched, the 6 executed plans made 4 R, and the 2 vetoed plans would have made 1 R.
        var executed = (await application.BoardTrades.OfContributorsAsync(null, Cancellation))
            .Select(trade => trade.Trade.Result!.ResultInR!.Value)
            .ToList();

        Assert.Equal(6, executed.Count);
        Assert.Equal(RoleMeasures.OfAnalyst(matched: 8, missed: 4), analyst.Measure);
        Assert.Equal(RoleMeasures.OfStrategist(executed), strategist.Measure);
        Assert.Equal(RoleMeasures.OfRiskManager(executed, [-1m, 2m]), riskManager.Measure);

        // By hand: two thirds less a half, 4 R over 6 plans, and two thirds of an R less half an R.
        Assert.Equal((8m / 12m) - 0.5m, analyst.Measure.Value);
        Assert.Equal(4m / 6m, strategist.Measure.Value);
        Assert.Equal((4m / 6m) - 0.5m, riskManager.Measure.Value);
        Assert.Equal(new ReviewedPlans(Approved: 6, Vetoed: 2), riskManager.Measure.Reviewed);

        // And the score is the formula of FR-EXP-4, with the damping of the file.
        Assert.All(view.Slices, slice =>
        {
            Assert.True(slice.Enough);
            Assert.Equal(StrengthScore.Of(slice.Measure.Value!.Value, slice.Measure.Samples, Damping), slice.Score);
        });

        // It says nothing of what is left out, though two calls wait and one shadow trade is
        // open: such a number would be of samples that too few may contribute to.
        Assert.Equal((0, 0, 0, 0), (view.CallsAwaiting, view.CallsWithoutCandles, view.ShadowTradesOpen, view.ShadowTradesWithoutResult));

        // The pooled rows of a role are of the same numbers: here each has the one slice.
        foreach (var slice in view.Slices)
        {
            var pooled = Assert.Single(await application.BoardStrengths.OfRoleAsync(slice.Role, market: null, timeframe: null, TradingMode.Demo, Cancellation));

            Assert.Equal((slice.Model, slice.Role, slice.Measure, slice.Enough, slice.Score), (pooled.Model, pooled.Role, pooled.Measure, pooled.Enough, pooled.Score));
        }

        Assert.Empty(await application.BoardStrengths.OfRoleAsync(Role.SentimentAnalyst, market: null, timeframe: null, TradingMode.Demo, Cancellation));
    }

    [Fact]
    public async Task A_row_is_shown_only_when_enough_users_and_enough_samples_contribute_to_it()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        var gemini = await application.GiveModelAsync("gemini", Gemini, Morning);

        // Claude: three users with one scored call each, which is enough users, and 3 samples
        // of the 6.
        var ofClaude = await ContributorsAsync(application, users: 3);

        foreach (var (user, agent) in ofClaude)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 1);
        }

        // Gemini: two users with ten scored calls each, which is more than enough samples, and
        // 2 users of the 3.
        foreach (var (user, agent) in await ContributorsAsync(application, users: 2, first: 4))
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, gemini, Morning.AddHours(-5), matched: 10);
        }

        async Task<IReadOnlyList<RoleStrength>> SlicesAsync() =>
            (await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation)).Slices;

        async Task<IReadOnlyList<ModelStrength>> PooledAsync() =>
            await application.BoardStrengths.OfRoleAsync(Role.MarketAnalyst, market: null, timeframe: null, TradingMode.Demo, Cancellation);

        // Neither is answered, though five users and 23 samples are on the board in all: each
        // row is held to the rule by itself.
        Assert.Empty(await SlicesAsync());
        Assert.Empty(await PooledAsync());

        // Three more calls of one of the three, which missed: 6 samples of 3 users.
        await application.GiveCallsAsync(ofClaude[0].User.Id, ofClaude[0].AgentId, Role.MarketAnalyst, claude, Morning.AddDays(-1), missed: 3);

        // The row of Claude is there, and nothing of the answer says that Gemini has one.
        var shown = Assert.Single(await SlicesAsync());

        Assert.Equal((Claude, Role.MarketAnalyst, 6, 0m, (decimal?)0m), (shown.Model.Identifier, shown.Role, shown.Measure.Samples, shown.Measure.Value, shown.Score));
        Assert.Equal([Claude], (await PooledAsync()).Select(row => row.Model.Identifier));

        // A third user of Gemini with one call: 21 samples of 3 users.
        var third = Assert.Single(await ContributorsAsync(application, users: 1, first: 6));
        await application.GiveCallsAsync(third.User.Id, third.AgentId, Role.MarketAnalyst, gemini, Morning.AddHours(-5), matched: 1);

        Assert.Equal([(Claude, 6), (Gemini, 21)], (await SlicesAsync()).Select(slice => (slice.Model.Identifier, slice.Measure.Samples)));
    }

    [Fact]
    public async Task A_plan_counts_as_a_sample_as_a_call_does_and_the_sides_of_a_Risk_Manager_are_counted_together()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        (Role, Guid)[] team = [(Role.Strategist, claude), (Role.RiskManager, claude)];

        // Two users with two executed plans each: 4 samples of 2 users, for the Strategist and
        // for the Risk Manager alike.
        var contributors = await application.GiveContributorsAsync(users: 2, tradesEach: 2, Morning.AddHours(-3), team);

        async Task<IEnumerable<(Role Role, int Samples)>> SlicesAsync() =>
            (await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation))
                .Slices.Select(slice => (slice.Role, slice.Measure.Samples));

        Assert.Empty(await SlicesAsync());

        // A third user vetoed two plans, and executed none: the Risk Manager has 6 samples of
        // 3 users, on both sides together, and the Strategist still 4 of 2.
        var third = Assert.Single(await ContributorsAsync(application, users: 1, first: 3));
        await application.GiveShadowTradeAsync(third.User.Id, third.AgentId, claude, Morning.AddHours(-9), resultInR: -1m);
        await application.GiveShadowTradeAsync(third.User.Id, third.AgentId, claude, Morning.AddHours(-8), resultInR: -1m);

        Assert.Equal([(Role.RiskManager, 6)], await SlicesAsync());

        // Two plans of the third are executed: the Strategist has 6 samples of 3 users as well.
        await application.GiveTradesAsync(third.User.Id, third.AgentId, count: 2, Morning.AddHours(-2), team);

        Assert.Equal([(Role.Strategist, 6), (Role.RiskManager, 8)], await SlicesAsync());

        // A vetoed plan that has no result is no sample, and neither is its user a contributor.
        await application.GiveShadowTradeAsync(contributors[0].User.Id, contributors[0].AgentId, claude, Morning.AddHours(-7), resultInR: null, outcome: ShadowOutcome.NotEntered);

        Assert.Equal([(Role.Strategist, 6), (Role.RiskManager, 8)], await SlicesAsync());
    }

    [Fact]
    public async Task A_pooled_row_is_held_to_the_rule_by_what_it_adds_up_and_is_of_the_samples_and_not_of_the_measures()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);

        // Two users on Spot on the hour, whose analyst was right 2 times of 2 each, and one on
        // Futures on 4 hours, whose analyst was wrong 8 times of 8.
        var onSpot = await ContributorsAsync(application, users: 2);
        var onFutures = Assert.Single(await ContributorsAsync(application, users: 1, first: 3, market: Market.Futures, timeframe: Timeframe.FourHours));

        foreach (var (user, agent) in onSpot)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 2);
        }

        await application.GiveCallsAsync(onFutures.User.Id, onFutures.AgentId, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 8);

        Task<IReadOnlyList<ModelStrength>> PooledAsync(Market? market = null, Timeframe? timeframe = null) =>
            application.BoardStrengths.OfRoleAsync(Role.MarketAnalyst, market, timeframe, TradingMode.Demo, Cancellation);

        // No slice is shown: one is of 2 users, and the other of 1.
        Assert.Empty((await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation)).Slices);

        // Over every market and timeframe, the row is of 3 users and 12 samples, and is shown:
        // 4 of 12 calls matched, which is a sixth below a half. Not 0, which the two measures
        // come to on average.
        var pooled = Assert.Single(await PooledAsync());

        Assert.Equal(RoleMeasures.OfAnalyst(matched: 4, missed: 8), pooled.Measure);
        Assert.Equal((4m / 12m) - 0.5m, pooled.Measure.Value);
        Assert.Equal((true, (decimal?)StrengthScore.Of(pooled.Measure.Value!.Value, samples: 12, Damping)), (pooled.Enough, pooled.Score));

        // With a market or a timeframe chosen, a row adds up less, and is held to the rule by
        // that: neither is shown.
        Assert.Empty(await PooledAsync(Market.Spot));
        Assert.Empty(await PooledAsync(timeframe: Timeframe.FourHours));
        Assert.Empty(await PooledAsync(Market.Futures, Timeframe.FourHours));
    }

    [Fact]
    public async Task The_samples_of_a_user_who_left_the_board_are_left_out_at_once_and_counted_again_when_they_come_back()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        (Role, Guid)[] team = [(Role.Strategist, claude), (Role.RiskManager, claude)];

        // Four users, each with two executed plans, two scored calls, and two vetoed plans.
        var contributors = await application.GiveContributorsAsync(users: 4, tradesEach: 2, Morning.AddHours(-3), team);

        foreach (var (user, agent) in contributors)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 2);
            await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-40), resultInR: -1m);
            await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-41), resultInR: -1m);
        }

        var (third, fourth) = (contributors[2].User.Id, contributors[3].User.Id);

        async Task<IEnumerable<(Role Role, int Samples)>> SlicesAsync() =>
            (await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation))
                .Slices.Select(slice => (slice.Role, slice.Measure.Samples));

        Assert.Equal([(Role.MarketAnalyst, 8), (Role.Strategist, 8), (Role.RiskManager, 16)], await SlicesAsync());

        // The fourth leaves the board: the calls, the executed plans, and the vetoed plans of
        // three users are left, and counted.
        await application.BoardContribution.SetAsync(fourth, contributes: false, Cancellation);

        Assert.Equal([(Role.MarketAnalyst, 6), (Role.Strategist, 6), (Role.RiskManager, 12)], await SlicesAsync());
        Assert.Equal(
            [12],
            (await application.BoardStrengths.OfRoleAsync(Role.RiskManager, market: null, timeframe: null, TradingMode.Demo, Cancellation))
                .Select(row => row.Measure.Samples));

        // The third leaves as well: what is left is of 2 users, and nothing is shown.
        await application.BoardContribution.SetAsync(third, contributes: false, Cancellation);

        Assert.Empty(await SlicesAsync());
        Assert.Empty(await application.BoardStrengths.OfRoleAsync(Role.RiskManager, market: null, timeframe: null, TradingMode.Demo, Cancellation));

        // Their own scores are as they were: leaving the board changes nothing of them.
        var own = await application.RoleStrengths.OfUserAsync(third, TrackRecordFilter.None, TradingMode.Demo, Cancellation);

        Assert.Equal(
            [(Role.MarketAnalyst, 2), (Role.Strategist, 2), (Role.RiskManager, 4)],
            own.Slices.Select(slice => (slice.Role, slice.Measure.Samples)));

        // And each comes back, with everything that they have.
        await application.BoardContribution.SetAsync(third, contributes: true, Cancellation);

        Assert.Equal([(Role.MarketAnalyst, 6), (Role.Strategist, 6), (Role.RiskManager, 12)], await SlicesAsync());

        await application.BoardContribution.SetAsync(fourth, contributes: true, Cancellation);

        Assert.Equal([(Role.MarketAnalyst, 8), (Role.Strategist, 8), (Role.RiskManager, 16)], await SlicesAsync());
    }

    [Fact]
    public async Task Demo_and_Live_are_never_added_up_and_the_filter_chooses_among_the_slices()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);

        // Three users with one scored call in each mode: three in Demo and three in Live,
        // which is six in all, and enough in neither.
        var contributors = await ContributorsAsync(application, users: 3);

        foreach (var (user, agent) in contributors)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 1);
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 1, mode: TradingMode.Live);
        }

        Task<RoleStrengthView> OfAsync(TradingMode mode, TrackRecordFilter? filter = null) =>
            application.BoardStrengths.OfEveryoneAsync(filter ?? TrackRecordFilter.None, mode, Cancellation);

        Assert.Empty((await OfAsync(TradingMode.Demo)).Slices);
        Assert.Empty((await OfAsync(TradingMode.Live)).Slices);

        // One more call each in Demo, ten days ago: Demo has 6 samples of 3 users, and Live still 3.
        foreach (var (user, agent) in contributors)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddDays(-10), matched: 1);
        }

        var demo = await OfAsync(TradingMode.Demo);

        Assert.Equal((TradingMode.Demo, 6, 0.5m), (demo.Mode, Assert.Single(demo.Slices).Measure.Samples, demo.Slices[0].Measure.Value));
        Assert.Empty((await OfAsync(TradingMode.Live)).Slices);
        Assert.Empty(await application.BoardStrengths.OfRoleAsync(Role.MarketAnalyst, market: null, timeframe: null, TradingMode.Live, Cancellation));

        // The mode of the filter is not gone by: whoever asks says the mode.
        Assert.Equal(demo.Slices, (await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Mode = TradingMode.Live })).Slices);

        // What is chosen leaves the other slices out, and a choice that leaves too few is not
        // shown: the calls of the last week are 3.
        Assert.Single((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Role = Role.MarketAnalyst, Market = Market.Spot, Timeframe = Timeframe.OneHour })).Slices);
        Assert.Empty((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Role = Role.Strategist })).Slices);
        Assert.Empty((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Market = Market.Futures })).Slices);
        Assert.Empty((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Timeframe = Timeframe.OneDay })).Slices);
        Assert.Empty((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Period = TrackPeriod.Last7Days })).Slices);
        Assert.Single((await OfAsync(TradingMode.Demo, TrackRecordFilter.None with { Period = TrackPeriod.Last30Days })).Slices);
    }

    [Fact]
    public async Task With_one_user_and_the_least_gates_the_board_says_what_the_own_scores_of_that_user_say()
    {
        // A file that shows a row from one user and one sample on: so the board is of one
        // user's samples, and is held to that user's own scores.
        using var application = Application(minUsers: 1, minSamples: 1);
        var user = await application.RegisterVerifiedAsync("ada@example.com");
        var hourly = await application.GiveAgentAsync(user.Id, Morning.AddDays(-60), name: "Hourly");
        var futures = await application.GiveAgentAsync(
            user.Id, Morning.AddDays(-60), name: "Futures", market: Market.Futures, timeframe: Timeframe.FourHours);
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        var gemini = await application.GiveModelAsync("gemini", Gemini, Morning);
        (Role, Guid)[] team = [(Role.Strategist, gemini), (Role.RiskManager, claude)];

        // Calls of both analysts, executed plans, and vetoed plans, on two markets and two
        // timeframes, in both modes, of the last days and of a month ago. Some slices have the
        // minimum sample and some have not, and one Risk Manager has no vetoed plan.
        await application.GiveCallsAsync(user.Id, hourly, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 4, missed: 1, awaiting: 2);
        await application.GiveCallsAsync(user.Id, futures, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 1, missed: 7);
        await application.GiveCallsAsync(user.Id, hourly, Role.SentimentAnalyst, gemini, Morning.AddDays(-30), matched: 2, missed: 1);
        await application.GiveCallsAsync(user.Id, hourly, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 5, mode: TradingMode.Live);

        foreach (var hour in Enumerable.Range(0, 4))
        {
            await application.GiveTradeAsync(user.Id, hourly, Morning.AddHours(-20 + hour), resultInR: 1.25m, roles: team);
            await application.GiveTradeAsync(user.Id, futures, Morning.AddDays(-30).AddHours(hour), resultInR: -0.75m, roles: team);
            await application.GiveTradeAsync(user.Id, hourly, Morning.AddHours(-50 + hour), resultInR: -2m, mode: TradingMode.Live, roles: team);
        }

        await application.GiveShadowTradeAsync(user.Id, hourly, claude, Morning.AddHours(-40), resultInR: -1.2m);
        await application.GiveShadowTradeAsync(user.Id, hourly, claude, Morning.AddHours(-41), resultInR: 0.4m);
        await application.GiveShadowTradeAsync(user.Id, hourly, gemini, Morning.AddHours(-42), resultInR: 3m);
        await application.GiveShadowTradeAsync(user.Id, hourly, claude, Morning.AddHours(-43), resultInR: 1m, mode: TradingMode.Live);

        TrackRecordFilter[] filters =
        [
            TrackRecordFilter.None,
            TrackRecordFilter.None with { Role = Role.MarketAnalyst },
            TrackRecordFilter.None with { Role = Role.Strategist },
            TrackRecordFilter.None with { Role = Role.RiskManager },
            TrackRecordFilter.None with { Market = Market.Futures },
            TrackRecordFilter.None with { Timeframe = Timeframe.OneHour },
            TrackRecordFilter.None with { Period = TrackPeriod.Last7Days },
            TrackRecordFilter.None with { Role = Role.RiskManager, Market = Market.Spot, Period = TrackPeriod.Last90Days },
        ];

        foreach (var mode in Enum.GetValues<TradingMode>())
        {
            // Every slice: the same model, role, market, and timeframe, with the same measure,
            // the same sample, and the same score, in the same order.
            foreach (var filter in filters)
            {
                var own = await application.RoleStrengths.OfUserAsync(user.Id, filter, mode, Cancellation);
                var board = await application.BoardStrengths.OfEveryoneAsync(filter, mode, Cancellation);

                Assert.Equal(own.Slices, board.Slices);
                Assert.Equal((own.Mode, own.MinSamples, own.Damping), (board.Mode, board.MinSamples, board.Damping));
            }

            // And every pooled row, over whatever is left open.
            foreach (var role in Enum.GetValues<Role>())
            {
                foreach (var (market, timeframe) in new (Market?, Timeframe?)[]
                    {
                        (null, null), (Market.Spot, null), (null, Timeframe.FourHours), (Market.Futures, Timeframe.FourHours),
                    })
                {
                    Assert.Equal(
                        await application.RoleStrengths.OfRoleAsync(user.Id, role, market, timeframe, mode, Cancellation),
                        await application.BoardStrengths.OfRoleAsync(role, market, timeframe, mode, Cancellation));
                }
            }
        }

        // The test has something to compare: slices with a score, below the minimum sample, and
        // with a sample and no measure, in both modes.
        var demo = await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation);

        Assert.Equal(8, demo.Slices.Count);
        Assert.Contains(demo.Slices, slice => slice.Score is not null);
        Assert.Contains(demo.Slices, slice => !slice.Enough);
        Assert.Contains(demo.Slices, slice => slice.Enough && slice.Measure.Value is null);
        Assert.Equal(3, (await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Live, Cancellation)).Slices.Count);
    }

    [Fact]
    public async Task An_answer_of_the_board_names_no_user_no_agent_no_cycle_and_no_trade()
    {
        using var application = Application();
        var claude = await application.GiveModelAsync("claude", Claude, Morning);
        (Role, Guid)[] team = [(Role.Strategist, claude), (Role.RiskManager, claude)];
        var contributors = await application.GiveContributorsAsync(users: 3, tradesEach: 2, Morning.AddHours(-3), team);
        var cycles = new List<Guid>();

        foreach (var (user, agent) in contributors)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 2);
            cycles.Add(await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-40), resultInR: -1m));
        }

        var view = await application.BoardStrengths.OfEveryoneAsync(TrackRecordFilter.None, TradingMode.Demo, Cancellation);
        var pooled = await application.BoardStrengths.OfRoleAsync(Role.RiskManager, market: null, timeframe: null, TradingMode.Demo, Cancellation);

        Assert.Equal(3, view.Slices.Count);
        Assert.Single(pooled);

        // Everything that the answers say, written out: no id of a user, of an agent, of a
        // cycle, or of a position is in it, and no address.
        var said = JsonSerializer.Serialize(view) + JsonSerializer.Serialize(pooled);
        var trades = await application.BoardTrades.OfContributorsAsync(null, Cancellation);

        Assert.Contains(claude.ToString(), said);
        Assert.All(contributors, contributor =>
        {
            Assert.DoesNotContain(contributor.User.Id.ToString(), said);
            Assert.DoesNotContain(contributor.AgentId.ToString(), said);
            Assert.DoesNotContain(contributor.User.Email, said);
        });
        Assert.All(cycles, cycle => Assert.DoesNotContain(cycle.ToString(), said));
        Assert.All(trades, trade => Assert.DoesNotContain(trade.Trade.PositionId.ToString(), said));

        // And by the types of an answer, nothing of it could: everything that a view of the
        // board and a pooled row can hold, by the types of their members.
        var held = new HashSet<Type>();
        var open = new Queue<Type>([typeof(RoleStrengthView), typeof(ModelStrength)]);

        while (open.TryDequeue(out var type))
        {
            // What a list holds, and what may be nothing.
            type = Nullable.GetUnderlyingType(type) ?? type;

            if (type != typeof(string) && typeof(IEnumerable).IsAssignableFrom(type))
            {
                foreach (var of in type.GetGenericArguments())
                {
                    open.Enqueue(of);
                }

                continue;
            }

            if (type.Namespace?.StartsWith("Ecnanib", StringComparison.Ordinal) != true || !held.Add(type))
            {
                continue;
            }

            foreach (var member in type.GetProperties(BindingFlags.Public | BindingFlags.Instance))
            {
                open.Enqueue(member.PropertyType);
            }
        }

        // The rows, their measure, and what names a model of the catalog, which is the same for
        // everyone. Nothing that a sample is read as.
        Assert.Contains(typeof(RoleMeasure), held);
        Assert.DoesNotContain(typeof(ContributedTrade), held);
        Assert.DoesNotContain(typeof(ClosedTrade), held);
        Assert.DoesNotContain(typeof(AnalystCall), held);
        Assert.DoesNotContain(typeof(ShadowTrade), held);

        var members = held
            .SelectMany(type => type.GetProperties(BindingFlags.Public | BindingFlags.Instance).Select(member => (Type: type, Member: member)))
            .ToList();

        // The one id that an answer holds is that of a model of the catalog.
        Assert.Equal(
            ["CatalogModel.Id"],
            members
                .Where(held => (Nullable.GetUnderlyingType(held.Member.PropertyType) ?? held.Member.PropertyType) == typeof(Guid))
                .Select(held => $"{held.Type.Name}.{held.Member.Name}"));

        // And no member is named for a user, an agent, a cycle, a position, a balance, or what was traded.
        Assert.DoesNotContain(members, held => new[] { "UserId", "Agent", "Cycle", "Position", "Owner", "Email", "Balance", "Symbol" }
            .Any(word => held.Member.Name.Contains(word, StringComparison.OrdinalIgnoreCase)));

        // The board takes no user: neither question has a place for one.
        Assert.All(
            typeof(IBoardStrengths).GetMethods(),
            method => Assert.DoesNotContain(method.GetParameters(), parameter => parameter.ParameterType == typeof(Guid)));
    }

    /// <summary>The application, with numbers that a test reaches with a few users and samples.</summary>
    private static AccountsApplication Application(int minUsers = 3, int minSamples = 6) =>
        AgentsApplication.With(
            new StandInMarketData(),
            new TestClock(Morning),
            settings: file => file
                .With("Experience:MinSamples", MinSamples)
                .With("Experience:Damping", Damping)
                .With("Experience:Board:MinUsers", minUsers)
                .With("Experience:Board:MinTrades", minSamples));

    /// <summary>
    /// Registers some users, and gives each an agent with no team and no trade: a test gives
    /// them the calls and the plans that it is about.
    /// </summary>
    private static Task<IReadOnlyList<(StoredUser User, Guid AgentId)>> ContributorsAsync(
        AccountsApplication application, int users, int first = 1, Market market = Market.Spot, Timeframe timeframe = Timeframe.OneHour) =>
        application.GiveContributorsAsync(users, tradesEach: 0, Morning.AddHours(-1), roles: [], market: market, timeframe: timeframe, first: first);
}
