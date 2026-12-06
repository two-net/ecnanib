using Ecnanib.DecisionEngine;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// The error rate of the calls to the models, as an operator status screen shows it (FR-OPS-2):
/// how many calls of the roles were made in the last 24 hours, of every user, and how many of
/// them did not end with a valid result. It is counted from the recorded calls of the roles
/// (FR-TEAM-8), and says two numbers and nothing of any user (FR-OPS-5). See "What is not asked
/// for by owner" in docs/ownership.md.
/// </summary>
public class RoleCallRateTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    // Noon of a day, UTC.
    private static readonly DateTimeOffset Now = new(2026, 11, 30, 12, 0, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_calls_of_the_last_day_are_counted_across_users_with_those_that_did_not_end_with_a_valid_result()
    {
        using var application = new AccountsApplication(clock: new TestClock(Now));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Now.AddDays(-2));
        var ofGrace = await application.GiveAgentAsync(grace.Id, Now.AddDays(-2));

        // A cycle of Ada's agent an hour ago: the Market Analyst answered, the Sentiment Analyst
        // did not answer in time and answered when it was called once more, and the Strategist
        // answered with a plan that the validation rejected.
        var hourAgo = Now.AddHours(-1);
        await application.GiveCallsAsync(ada.Id, ofAda, hourAgo,
        [
            new GivenCall(Role.MarketAnalyst, hourAgo.AddSeconds(3)),
            new GivenCall(Role.SentimentAnalyst, hourAgo.AddSeconds(3), Outcome: RoleCallOutcome.TimedOut),
            new GivenCall(Role.SentimentAnalyst, hourAgo.AddSeconds(20), Attempt: 2),
            new GivenCall(Role.Strategist, hourAgo.AddSeconds(25)),
        ]);
        application.Database.Execute(
            "UPDATE role_outputs SET validation = 'Rejected', rejection = 'stop_loss: Range' WHERE role = 'Strategist'");

        // A cycle of Grace's agent 23 hours ago, whose provider failed, and a test cycle that
        // she ran two hours ago: a call of a test cycle is a call like any other.
        await application.GiveCallsAsync(grace.Id, ofGrace, Now.AddHours(-23),
        [
            new GivenCall(Role.MarketAnalyst, Now.AddHours(-23).AddSeconds(3), Outcome: RoleCallOutcome.Failed),
        ]);
        await application.GiveCallsAsync(grace.Id, ofGrace, Now.AddHours(-2),
        [
            new GivenCall(Role.RiskManager, Now.AddHours(-2).AddSeconds(3)),
        ], CycleKind.Test);

        var rate = await application.RoleCallRates.RecentAsync(Cancellation);

        // Six calls of both users, of which three did not end with a valid result: the one
        // that timed out, the one that was rejected, and the one that failed. The call that was
        // made once more is a call of its own.
        Assert.Equal(new RoleCallRate(TimeSpan.FromHours(24), Calls: 6, Failed: 3), rate);
        Assert.Equal(RoleCallRate.Recent, rate.Window);
        Assert.Equal(50m, rate.FailedPercent);

        Assert.Equal(
            ["Rejected|1", "NoResult|2", "Valid|3"],
            application.Database.Column(
                "SELECT validation || '|' || count(*) FROM role_outputs GROUP BY validation ORDER BY count(*), validation"));

        // The answer is numbers and a span of time: it has no place for a user, an agent, a
        // model, or anything that a model answered (FR-OPS-5).
        Assert.All(
            typeof(RoleCallRate).GetProperties(),
            property => Assert.Contains(property.PropertyType, new[] { typeof(TimeSpan), typeof(int), typeof(decimal?) }));
    }

    [Fact]
    public async Task A_row_that_says_that_no_call_was_made_is_no_call_and_every_other_outcome_is_one()
    {
        using var application = new AccountsApplication(clock: new TestClock(Now));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Now.AddDays(-2));

        // A cycle for each outcome that a call can have, a minute apart, each with one row.
        var outcomes = Enum.GetValues<RoleCallOutcome>();
        for (var minute = 0; minute < outcomes.Length; minute++)
        {
            var closedAt = Now.AddHours(-1).AddMinutes(minute);

            await application.GiveCallsAsync(ada.Id, agent, closedAt, [new GivenCall(Role.Strategist, closedAt.AddSeconds(3), Outcome: outcomes[minute])]);
        }

        var rate = await application.RoleCallRates.RecentAsync(Cancellation);

        // No call was made where the user had no key, and where the calls to the provider or
        // with the key were paused: such a row is no call, and so none that failed. Every other
        // row is a call, and only the one that the model answered ended with a valid result.
        RoleCallOutcome[] notMade = [RoleCallOutcome.NoKey, RoleCallOutcome.ProviderPaused, RoleCallOutcome.KeyPaused];

        Assert.Equal(outcomes.Length - notMade.Length, rate.Calls);
        Assert.Equal(rate.Calls - 1, rate.Failed);
        Assert.Equal((7, 6), (rate.Calls, rate.Failed));

        // With those rows alone, no call was made, and no rate is said: not one of nothing.
        application.Database.Execute(
            "DELETE FROM role_outputs WHERE outcome NOT IN ('NoKey', 'ProviderPaused', 'KeyPaused')");

        var none = await application.RoleCallRates.RecentAsync(Cancellation);

        Assert.Equal((0, 0, null), (none.Calls, none.Failed, none.FailedPercent));
        Assert.Equal(3L, application.Database.Scalar<long>("SELECT count(*) FROM role_outputs"));
    }

    [Fact]
    public async Task A_call_of_more_than_24_hours_ago_is_not_counted()
    {
        var clock = new TestClock(Now);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Now.AddDays(-3));

        // Three calls that failed: one of two days ago, one of a second more than 24 hours ago,
        // and one of 24 hours ago to the second. And one of a minute ago that was answered.
        await application.GiveCallsAsync(ada.Id, agent, Now.AddDays(-2),
        [
            new GivenCall(Role.MarketAnalyst, Now.AddDays(-2), Outcome: RoleCallOutcome.Failed),
        ]);
        await application.GiveCallsAsync(ada.Id, agent, Now.AddHours(-25),
        [
            new GivenCall(Role.MarketAnalyst, Now.AddHours(-24).AddSeconds(-1), Outcome: RoleCallOutcome.Failed),
            new GivenCall(Role.Strategist, Now.AddHours(-24), Outcome: RoleCallOutcome.Failed),
        ]);
        await application.GiveCallsAsync(ada.Id, agent, Now.AddMinutes(-1), [new GivenCall(Role.MarketAnalyst, Now.AddMinutes(-1))]);

        // The span ends now, by the clock of the service, and is 24 hours long.
        var rate = await application.RoleCallRates.RecentAsync(Cancellation);

        Assert.Equal((2, 1, 50m), (rate.Calls, rate.Failed, rate.FailedPercent));

        // A second on, the call of 24 hours ago is out of it.
        clock.Set(Now.AddSeconds(1));

        var later = await application.RoleCallRates.RecentAsync(Cancellation);

        Assert.Equal((1, 0, 0m), (later.Calls, later.Failed, later.FailedPercent));

        // Two days on, nothing is in it. The rows are there still: nothing is stored of a rate,
        // and asking deletes nothing.
        clock.Set(Now.AddDays(2));

        var muchLater = await application.RoleCallRates.RecentAsync(Cancellation);

        Assert.Equal((0, 0, null), (muchLater.Calls, muchLater.Failed, muchLater.FailedPercent));
        Assert.Equal(4L, application.Database.Scalar<long>("SELECT count(*) FROM role_outputs"));
    }

    [Fact]
    public async Task With_no_recorded_call_no_call_was_made_and_no_rate_is_said()
    {
        using var application = new AccountsApplication(clock: new TestClock(Now));

        var rate = await application.RoleCallRates.RecentAsync(Cancellation);

        Assert.Equal(new RoleCallRate(RoleCallRate.Recent, Calls: 0, Failed: 0), rate);
        Assert.Null(rate.FailedPercent);
    }
}
