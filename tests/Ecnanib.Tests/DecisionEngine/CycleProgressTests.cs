using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.Platform.LiveUpdates;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.LiveUpdates;
using Ecnanib.Tests.Logging;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// Cycle progress updates in the UI without a manual refresh (FR-NTF-2), and each role of the
/// team moves through waiting, working, done, or failed as the cycle progresses (FR-ANI-1). A
/// cycle is recorded once, when it ends, so while it runs it says each step that it comes to,
/// what each role does, and what it has found so far, in memory, for its user alone, and tells
/// the open pages of that user that it moved on. It is kept for a moment after it has ended,
/// with how each role ended, what it found, and its outcome. See "The progress of a cycle" in
/// docs/cycles.md.
/// </summary>
/// <remarks>
/// The models, the keys, the records, and what places the orders are stand-ins, and the
/// exchange has all the market data. A test holds the call of a role to look at a cycle while
/// it runs.
/// </remarks>
public class CycleProgressTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    /// <summary>A close of a candle of 15 minutes, which is when the cycles of these tests run.</summary>
    private static readonly DateTimeOffset Quarter = new(2026, 11, 18, 10, 15, 0, TimeSpan.Zero);

    private const RoleState Waiting = RoleState.Waiting;
    private const RoleState Working = RoleState.Working;
    private const RoleState Done = RoleState.Done;
    private const RoleState Failed = RoleState.Failed;

    [Fact]
    public async Task A_cycle_says_each_step_that_it_comes_to_and_what_each_role_does_for_its_user_alone_and_has_ended_once_it_is_recorded()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var progress = cycles.Application.CycleProgress;
        var (user, another) = (Guid.NewGuid(), Guid.NewGuid());
        var agent = cycles.Agents!.Give(user);
        var theirs = cycles.Agents!.Give(another);

        await cycles.Application.LiveSignals.ListensAsync();
        using var follows = new Following(cycles.Application.LiveSignals, user);

        Assert.Empty(progress.OfAgent(user, agent));

        // No call ends until the test lets it.
        cycles.Models.Hold(Enum.GetValues<Role>());
        var run = cycles.RunAsync(Quarter);

        // Step 3: the two analysts are being called. Before them, the orders of the agent were
        // settled, its loss limits were evaluated, and its data package was built.
        await cycles.Models.StartedAsync(Role.MarketAnalyst, calls: 2);
        await cycles.Models.StartedAsync(Role.SentimentAnalyst, calls: 2);

        var running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal((CycleKind.Scheduled, Quarter, Quarter), (running.Kind, running.ClosedAt, running.StartedAt));
        Assert.Equal([CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts], running.Steps.Select(reached => reached.Step));
        Assert.All(running.Steps, reached => Assert.Equal(Quarter, reached.At));

        // It runs, and the two analysts work. The Strategist and the Risk Manager wait: the
        // cycle has not come to them.
        Assert.Null(running.EndedAt);
        Assert.Equal(Enum.GetValues<Role>(), running.Roles.Select(role => role.Role));
        Assert.Equal([Working, Working, Waiting, Waiting], StatesOf(running));

        // It is asked for by owner: the cycle of an agent of another user is not found, and
        // each user finds the cycle of their own agent.
        Assert.Empty(progress.OfAgent(another, agent));
        Assert.Empty(progress.OfAgent(user, theirs));
        Assert.Empty(progress.OfAgent(user, Guid.NewGuid()));
        Assert.NotEqual(running.CycleId, Assert.Single(progress.OfAgent(another, theirs)).CycleId);

        // One analyst is over, and is said as done at once, while the other still works: the
        // step of the two is the same one.
        cycles.Models.Release(Role.MarketAnalyst);
        await Wait.UntilAsync(
            () => StatesOf(Assert.Single(progress.OfAgent(user, agent)))[0] == Done, "the Market Analyst to be said as done");

        running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal([Done, Working, Waiting, Waiting], StatesOf(running));
        Assert.Equal(CycleStep.Analysts, running.Steps[^1].Step);

        // Step 4, and step 5 for a plan that opens a position.
        cycles.Models.Release(Role.SentimentAnalyst);
        await cycles.Models.StartedAsync(Role.Strategist, calls: 2);

        running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal(CycleStep.Strategist, running.Steps[^1].Step);
        Assert.Equal([Done, Done, Working, Waiting], StatesOf(running));

        cycles.Models.Release(Role.Strategist);
        await cycles.Models.StartedAsync(Role.RiskManager, calls: 2);

        running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal(
            [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.RiskManager],
            running.Steps.Select(reached => reached.Step));
        Assert.Equal([Done, Done, Done, Working], StatesOf(running));

        cycles.Models.Release(Role.RiskManager);
        await run.Within();

        // The cycle is recorded, and has ended: it is kept for a moment, with how each role
        // ended, and its record says the rest.
        var ended = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal(running.CycleId, ended.CycleId);
        Assert.Equal(Quarter, ended.EndedAt);
        Assert.Equal(CycleStep.Recording, ended.Steps[^1].Step);
        Assert.Equal([Done, Done, Done, Done], StatesOf(ended));
        Assert.Equal(CycleOutcome.Approved, cycles.Records.Of(agent).Cycle.Outcome);

        // It is asked for by owner as before.
        Assert.Empty(progress.OfAgent(another, agent));
        Assert.NotNull(Assert.Single(progress.OfAgent(another, theirs)).EndedAt);

        // The open pages of its user were told each time: as it started, at each of its eight
        // steps, as each of the four calls of its roles was over, as each of its four roles
        // was, as its team had decided, as the Risk Guard had checked what went on, and as it
        // ended. A signal names the agent, and nothing of what was found or decided.
        Assert.Equal(Enumerable.Repeat(new LiveSignal(LiveSubject.CycleStep, agent), 20), follows.Heard);

        // Until the moment is over, to the last of it. Then it is kept no longer, and nothing
        // says so: what shows it asks again by itself.
        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd - TimeSpan.FromMilliseconds(1));
        Assert.Single(progress.OfAgent(user, agent));

        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd);
        Assert.Empty(progress.OfAgent(user, agent));
        Assert.Empty(progress.OfAgent(another, theirs));
        Assert.Equal(20, follows.Heard.Count);
    }

    [Fact]
    public async Task A_cycle_says_what_each_role_gave_as_the_role_is_over_and_what_became_of_its_plan_for_its_user_alone()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var progress = cycles.Application.CycleProgress;
        var (user, another) = (Guid.NewGuid(), Guid.NewGuid());
        var agent = cycles.Agents!.Give(user);

        // No call ends until the test lets it.
        cycles.Models.Hold(Enum.GetValues<Role>());
        var run = cycles.RunAsync(Quarter);

        await cycles.Models.StartedAsync(Role.MarketAnalyst);
        await cycles.Models.StartedAsync(Role.SentimentAnalyst);

        // The two analysts work: nothing is found yet, no call is over, and nothing is decided.
        var running = Assert.Single(progress.OfAgent(user, agent));
        var found = running.Findings;

        Assert.NotNull(found);
        Assert.Null(found.Market);
        Assert.Null(found.Sentiment);
        Assert.Null(found.Plan);
        Assert.Null(found.Review);
        Assert.Null(found.GoesOn);
        Assert.Empty(found.Checks);
        Assert.Null(found.NoEntry);
        Assert.Null(running.Outcome);
        Assert.All(running.Roles, role => Assert.Equal((0, null, null), (role.Attempts, role.LastOutcome, role.LastValidation)));

        // The Market Analyst is over, and its report is there at once, as it was validated:
        // the bias, the key levels, the read of the volatility, and the rationale that it gave.
        cycles.Models.Release(Role.MarketAnalyst);
        await Wait.UntilAsync(
            () => Assert.Single(progress.OfAgent(user, agent)).Findings?.Market is not null, "the report of the Market Analyst to be said");

        running = Assert.Single(progress.OfAgent(user, agent));
        var market = running.Findings!.Market!;

        Assert.Equal(
            (Bias.Bullish, Volatility.Normal, "Higher lows above the 50-period average."),
            (market.Bias, market.Volatility, market.Rationale));
        Assert.Equal(
            [(60000m, LevelKind.Support), (62500.5m, LevelKind.Resistance)],
            market.KeyLevels.Select(level => (level.Price, level.Kind)));

        // Its one call is over, and was valid. The other analyst still works, and has given nothing.
        Assert.Equal(
            [(Done, 1, RoleCallOutcome.Succeeded, RoleValidation.Valid), (Working, 0, null, null), (Waiting, 0, null, null), (Waiting, 0, null, null)],
            CallsOf(running));
        Assert.Null(running.Findings.Sentiment);

        // The Sentiment Analyst is over. The mark is the service's: the model says that live
        // data was available to it, and its call offered it no search (FR-CYC-3).
        cycles.Models.Release(Role.SentimentAnalyst);
        await cycles.Models.StartedAsync(Role.Strategist);

        running = Assert.Single(progress.OfAgent(user, agent));
        var sentiment = running.Findings!.Sentiment!;

        Assert.Equal(
            (Bias.Neutral, 0.6m, true, "Mixed headlines, with no clear lead."),
            (sentiment.Read.Bias, sentiment.Read.Confidence, sentiment.Read.LiveDataAvailable, sentiment.Read.Rationale));
        Assert.Equal(["A spot ETF saw record inflows."], sentiment.Read.NotableEvents);
        Assert.False(sentiment.LiveData);
        Assert.Same(market, running.Findings.Market);
        Assert.Null(running.Findings.Plan);

        // The Strategist is over: its plan is there, as it was planned. It opens a position,
        // so the Risk Manager reviews it, and until then the team has decided nothing.
        cycles.Models.Release(Role.Strategist);
        await cycles.Models.StartedAsync(Role.RiskManager);

        running = Assert.Single(progress.OfAgent(user, agent));
        var plan = running.Findings!.Plan!;

        Assert.Equal(
            (PlanAction.OpenLong, EntryType.Market, null, 59000m, 64000m, 0.01m, "A pullback into support, with the trend."),
            (plan.Action, plan.EntryType, plan.EntryPrice, plan.StopLoss, plan.TakeProfit, plan.RiskFraction, plan.Rationale));
        Assert.Null(running.Findings.Review);
        Assert.Null(running.Findings.GoesOn);
        Assert.Empty(running.Findings.Checks);
        Assert.Null(running.Outcome);

        // It is asked for by owner: another user finds nothing of it, whatever it has found.
        Assert.Empty(progress.OfAgent(another, agent));

        cycles.Models.Release(Role.RiskManager);
        await run.Within();

        // The cycle has ended, and is kept for a moment with all of it: the review, the plan
        // that went on, which is the plan as it was planned, and how the cycle ended.
        var ended = Assert.Single(progress.OfAgent(user, agent));
        found = ended.Findings!;

        Assert.Equal((ReviewVerdict.Approve, null, "The stop is beyond the level."), (found.Review!.Verdict, found.Review.RiskFraction, found.Review.Rationale));
        Assert.Same(plan, found.Plan);
        Assert.Same(plan, found.GoesOn);
        Assert.Equal(CycleOutcome.Approved, ended.Outcome);
        Assert.Null(found.NoEntry);
        Assert.All(CallsOf(ended), role => Assert.Equal((Done, 1, RoleCallOutcome.Succeeded, RoleValidation.Valid), role));

        // What the Risk Guard made of it: the verdict, the outcome of every rule, and the
        // size that it computed, with the prices that the size follows from: 1 percent of
        // 1000 over the 1000 from the price that the symbol last traded at to the stop-loss.
        var check = Assert.Single(found.Checks);

        Assert.Equal((1, PlanAction.OpenLong, GuardVerdict.Accepted), (check.Sequence, check.Action, check.Verdict));
        Assert.Equal(Enum.GetValues<GuardRule>(), check.Rules.Select(rule => rule.Rule));
        Assert.Equal((0.01m, 1, StandInMarket.LastPrice, 59000m), (check.Quantity, check.Leverage, check.EntryPrice, check.StopLoss));

        // It is what the record of the cycle keeps: the same check, rule by rule.
        var recorded = cycles.Records.Of(agent);

        Assert.Equal(recorded.Cycle.Outcome, ended.Outcome);
        Assert.Equal(
            recorded.Check.Rules.Select(rule => new RuleResult(rule.Rule, rule.Outcome, rule.Measured, rule.Threshold)),
            check.Rules);
        Assert.Equal(
            (recorded.Check.Check.Quantity, recorded.Check.Check.Leverage, recorded.Check.Check.EntryPrice),
            (check.Quantity, check.Leverage, check.EntryPrice));

        // It is kept with what it found until its moment is over, for its user alone. Then
        // nothing of it is: its record has it.
        Assert.Empty(progress.OfAgent(another, agent));

        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd - TimeSpan.FromMilliseconds(1));
        Assert.Same(plan, Assert.Single(progress.OfAgent(user, agent)).Findings!.Plan);

        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd);
        Assert.Empty(progress.OfAgent(user, agent));
    }

    [Fact]
    public async Task A_role_that_is_called_once_more_says_how_its_call_ended_while_the_next_one_is_under_way()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var progress = cycles.Application.CycleProgress;
        var user = Guid.NewGuid();
        var agent = cycles.Agents!.Give(user);

        // The first call of the Strategist times out, and the first answer of the Risk Manager
        // is rejected: it reduces the plan to more risk than was planned. Each is called once
        // more (FR-TEAM-9), and that call does not end until the test lets it.
        cycles.Models.Says(
            Role.Strategist,
            _ =>
            {
                cycles.Models.Hold(Role.Strategist);

                return StandInModels.TimedOut;
            });
        cycles.Models.Says(
            Role.RiskManager,
            _ =>
            {
                cycles.Models.Hold(Role.RiskManager);

                return StandInModels.Answered(TeamAnswers.Review("reduce", riskFraction: 0.5m));
            });

        var run = cycles.RunAsync(Quarter);

        await cycles.Models.StartedAsync(Role.Strategist, calls: 2);

        // The Strategist works on: one call of it is over, which timed out and gave nothing,
        // and it is being called once more. There is no plan yet.
        var running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal((Working, 1, RoleCallOutcome.TimedOut, RoleValidation.NoResult), CallsOf(running)[(int)Role.Strategist]);
        Assert.Null(running.Findings!.Plan);
        Assert.Equal(CycleStep.Strategist, running.Steps[^1].Step);

        cycles.Models.Release(Role.Strategist);
        await cycles.Models.StartedAsync(Role.RiskManager, calls: 2);

        // The second call gave the plan. The call of the Risk Manager succeeded, and its
        // answer was rejected: the call says so, and nothing of that answer is a finding.
        running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal((Done, 2, RoleCallOutcome.Succeeded, RoleValidation.Valid), CallsOf(running)[(int)Role.Strategist]);
        Assert.Equal((Working, 1, RoleCallOutcome.Succeeded, RoleValidation.Rejected), CallsOf(running)[(int)Role.RiskManager]);
        Assert.Equal(PlanAction.OpenLong, running.Findings!.Plan!.Action);
        Assert.Null(running.Findings.Review);
        Assert.Null(running.Outcome);

        cycles.Models.Release(Role.RiskManager);
        await run.Within();

        // Each role gave a valid result with its second call, and the cycle ended as its team decided.
        var ended = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal((Done, 2, RoleCallOutcome.Succeeded, RoleValidation.Valid), CallsOf(ended)[(int)Role.RiskManager]);
        Assert.Equal((ReviewVerdict.Approve, CycleOutcome.Approved), (ended.Findings!.Review!.Verdict, ended.Outcome));

        // The calls that it said are those that its record keeps.
        Assert.Equal(
            [
                (Role.MarketAnalyst, 1, RoleCallOutcome.Succeeded, RoleValidation.Valid),
                (Role.SentimentAnalyst, 1, RoleCallOutcome.Succeeded, RoleValidation.Valid),
                (Role.Strategist, 1, RoleCallOutcome.TimedOut, RoleValidation.NoResult),
                (Role.Strategist, 2, RoleCallOutcome.Succeeded, RoleValidation.Valid),
                (Role.RiskManager, 1, RoleCallOutcome.Succeeded, RoleValidation.Rejected),
                (Role.RiskManager, 2, RoleCallOutcome.Succeeded, RoleValidation.Valid),
            ],
            cycles.Records.Of(agent).Calls);
    }

    [Fact]
    public async Task Why_no_entry_was_placed_is_said_as_the_cycle_ends()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var progress = cycles.Application.CycleProgress;
        var user = Guid.NewGuid();
        var agent = cycles.Agents!.Give(user);

        // What places the orders skips the entry: the account does not cover it.
        cycles.Orders.NoEntry = NoEntryReason.QuoteBalance;

        await cycles.RunAsync(Quarter).Within();

        // The outcome stays the decision of the team, the check says that the plan was
        // accepted, and the cycle says why no entry followed, as its record does (FR-CYC-10).
        var ended = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal(CycleOutcome.Approved, ended.Outcome);
        Assert.Equal(GuardVerdict.Accepted, Assert.Single(ended.Findings!.Checks).Verdict);
        Assert.Equal(NoEntryReason.QuoteBalance, ended.Findings.NoEntry);
        Assert.Equal(NoEntryReason.QuoteBalance, cycles.Records.Of(agent).Cycle.NoEntry);
    }

    [Fact]
    public async Task A_cycle_that_goes_all_the_way_comes_to_eight_steps_in_the_order_of_the_decision_cycle()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var user = Guid.NewGuid();
        var agent = cycles.Agents!.Give(user);

        await cycles.Application.LiveSignals.ListensAsync();
        using var watching = Watching(cycles, user, agent);

        await cycles.RunAsync(Quarter).Within();

        // What a page that asked at every signal saw last, before the cycle was gone.
        var last = watching.Last;

        Assert.NotNull(last);
        Assert.Equal(
            [
                CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist,
                CycleStep.RiskManager, CycleStep.RiskGuard, CycleStep.Orders, CycleStep.Recording,
            ],
            last.Steps.Select(reached => reached.Step));

        // It placed what the Risk Guard accepted, and is recorded under the id that it ran with.
        Assert.Equal(last.CycleId, Assert.Single(cycles.Orders.Placed).CycleId);
        Assert.Equal(last.CycleId, cycles.Records.Of(agent).Cycle.Id);

        // What the page saw last is the cycle as it has ended, with every role done, and with
        // how it ended: what its team decided, which its record says as well.
        Assert.NotNull(last.EndedAt);
        Assert.Equal([Done, Done, Done, Done], StatesOf(last));
        Assert.Equal((CycleOutcome.Approved, CycleOutcome.Approved), (last.Outcome, cycles.Records.Of(agent).Cycle.Outcome));

        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd);
        Assert.Empty(cycles.Application.CycleProgress.OfAgent(user, agent));
    }

    [Fact]
    public async Task A_cycle_comes_only_to_the_steps_that_its_decision_leads_to()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var user = Guid.NewGuid();
        var agent = cycles.Agents!.Give(user);

        // The Strategist gives no valid result, twice: the cycle ends with no decision.
        cycles.Models.Says(Role.Strategist, "This is no plan.", "Neither is this.");

        await cycles.Application.LiveSignals.ListensAsync();
        using var watching = Watching(cycles, user, agent);

        await cycles.RunAsync(Quarter).Within();

        Assert.Equal(CycleOutcome.NoDecision, cycles.Records.Of(agent).Cycle.Outcome);

        // No plan was reviewed, checked, or placed, and the cycle is recorded all the same.
        Assert.Equal(
            [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.Recording],
            watching.Last!.Steps.Select(reached => reached.Step));

        // The Strategist has failed, also when it was called once more, and the cycle never
        // came to the Risk Manager, which waits as before.
        Assert.Equal([Done, Done, Failed, Waiting], StatesOf(watching.Last));

        // Both calls of the Strategist are over: each succeeded, and its answer was rejected.
        // The Risk Manager was not called.
        Assert.Equal((Failed, 2, RoleCallOutcome.Succeeded, RoleValidation.Rejected), CallsOf(watching.Last)[(int)Role.Strategist]);
        Assert.Equal((Waiting, 0, null, null), CallsOf(watching.Last)[(int)Role.RiskManager]);

        // The cycle says how it ended, with what the analysts gave and with no plan: an
        // answer that was rejected is no finding, and nothing went on.
        var found = watching.Last.Findings!;

        Assert.Equal(CycleOutcome.NoDecision, watching.Last.Outcome);
        Assert.NotNull(found.Market);
        Assert.NotNull(found.Sentiment);
        Assert.Null(found.Plan);
        Assert.Null(found.Review);
        Assert.Null(found.GoesOn);
        Assert.Empty(found.Checks);
    }

    [Fact]
    public async Task A_Sentiment_Analyst_that_gives_no_valid_result_has_failed_while_the_cycle_goes_on()
    {
        using var cycles = new CyclesApplication(Quarter, buildsPackages: true);
        var progress = cycles.Application.CycleProgress;
        var user = Guid.NewGuid();
        var agent = cycles.Agents!.Give(user);

        // The Sentiment Analyst gives no valid result, twice: the cycle continues with
        // sentiment marked unavailable (FR-TEAM-9).
        cycles.Models.Says(Role.SentimentAnalyst, "This is no report.", "Neither is this.");
        cycles.Models.Hold(Role.Strategist);

        var run = cycles.RunAsync(Quarter);
        await cycles.Models.StartedAsync(Role.Strategist);

        // The Strategist works with what there is, and the role that gave nothing says so.
        var running = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal(CycleStep.Strategist, running.Steps[^1].Step);
        Assert.Equal([Done, Failed, Working, Waiting], StatesOf(running));

        // It has no report of the Sentiment Analyst, and has that of the Market Analyst.
        Assert.Equal((Failed, 2, RoleCallOutcome.Succeeded, RoleValidation.Rejected), CallsOf(running)[(int)Role.SentimentAnalyst]);
        Assert.Null(running.Findings!.Sentiment);
        Assert.NotNull(running.Findings.Market);

        cycles.Models.Release(Role.Strategist);
        await run.Within();

        // It stays failed in the cycle as it has ended, whatever the others gave.
        var ended = Assert.Single(progress.OfAgent(user, agent));

        Assert.Equal([Done, Failed, Done, Done], StatesOf(ended));
        Assert.Equal(CycleOutcome.Approved, cycles.Records.Of(agent).Cycle.Outcome);
        Assert.Equal(CycleOutcome.Approved, ended.Outcome);
        Assert.Null(ended.Findings!.Sentiment);
        Assert.NotNull(ended.Findings.GoesOn);
    }

    [Fact]
    public async Task A_cycle_that_has_ended_gives_way_to_the_next_cycle_of_its_agent()
    {
        using var cycles = new CyclesApplication(Quarter, storedAgents: true, buildsPackages: true);
        var application = cycles.Application;
        var progress = application.CycleProgress;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(
            ada.Id, Quarter.AddDays(-1), state: AgentState.Running, timeframe: Timeframe.FifteenMinutes);

        await cycles.RunAsync(Quarter).Within();

        // The cycle of the close has ended, and is kept for a moment.
        var ended = Assert.Single(progress.OfAgent(ada.Id, agent));

        Assert.Equal((CycleKind.Scheduled, Quarter), (ended.Kind, ended.EndedAt));

        // Within that moment its user runs a test cycle: the team works again, and the page
        // shows that, and no longer how the cycle before ended.
        cycles.Clock.Set(Quarter + TimeSpan.FromSeconds(2));
        cycles.Models.Hold(Role.MarketAnalyst, Role.SentimentAnalyst);

        var test = application.TestCycles.RunAsync(ada.Id, agent, TestContext.Current.CancellationToken);
        await cycles.Models.StartedAsync(Role.MarketAnalyst, calls: 2);
        await cycles.Models.StartedAsync(Role.SentimentAnalyst, calls: 2);

        var running = Assert.Single(progress.OfAgent(ada.Id, agent));

        Assert.Equal(CycleKind.Test, running.Kind);
        Assert.Null(running.EndedAt);
        Assert.Equal([Working, Working, Waiting, Waiting], StatesOf(running));

        cycles.Models.Release(Role.MarketAnalyst);
        cycles.Models.Release(Role.SentimentAnalyst);

        Assert.Equal(TestCycleOutcome.Recorded, (await test.WaitAsync(TimeSpan.FromSeconds(30), TestContext.Current.CancellationToken)).Outcome);

        // The test cycle is kept in its turn, from when it ended.
        Assert.Equal(Quarter + TimeSpan.FromSeconds(2), Assert.Single(progress.OfAgent(ada.Id, agent)).EndedAt);

        cycles.Clock.Set(Quarter + TimeSpan.FromSeconds(2) + RunningCycle.KeptAfterEnd);
        Assert.Empty(progress.OfAgent(ada.Id, agent));
    }

    [Fact]
    public async Task A_test_cycle_is_told_apart_settles_and_places_nothing_and_runs_beside_the_cycle_of_a_close()
    {
        using var cycles = new CyclesApplication(Quarter, storedAgents: true, buildsPackages: true);
        var application = cycles.Application;
        var progress = application.CycleProgress;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var agent = await application.GiveAgentAsync(
            ada.Id, Quarter.AddDays(-1), state: AgentState.Running, timeframe: Timeframe.FifteenMinutes);

        await application.LiveSignals.ListensAsync();
        using var graceFollows = new Following(application.LiveSignals, grace.Id);

        // The cycle of the close runs, and its user runs a test cycle of the same agent beside it.
        cycles.Models.Hold(Role.MarketAnalyst);

        var ofTheClose = cycles.RunAsync(Quarter);
        await cycles.Models.StartedAsync(Role.MarketAnalyst);

        var test = application.TestCycles.RunAsync(ada.Id, agent, TestContext.Current.CancellationToken);
        await cycles.Models.StartedAsync(Role.MarketAnalyst, calls: 2);

        // Each is kept under its own id, and says its own steps: a test cycle settles nothing.
        var both = progress.OfAgent(ada.Id, agent);

        Assert.Equal(2, both.Count);
        Assert.Equal(2, both.Select(running => running.CycleId).Distinct().Count());
        Assert.Equal(
            [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts],
            both.Single(running => running.Kind == CycleKind.Scheduled).Steps.Select(reached => reached.Step));
        Assert.Equal(
            [CycleStep.DataPackage, CycleStep.Analysts],
            both.Single(running => running.Kind == CycleKind.Test).Steps.Select(reached => reached.Step));
        Assert.All(both, running => Assert.Equal(Quarter, running.ClosedAt));

        // Another user finds neither.
        Assert.Empty(progress.OfAgent(grace.Id, agent));

        // A page that asks at every signal sees the test cycle through to its record: it comes
        // to no orders, for it places none.
        using var watching = Watching(cycles, ada.Id, agent, CycleKind.Test);

        cycles.Models.Release(Role.MarketAnalyst);

        Assert.Equal(TestCycleOutcome.Recorded, (await test.WaitAsync(TimeSpan.FromSeconds(30), TestContext.Current.CancellationToken)).Outcome);
        await ofTheClose.Within();

        Assert.Equal(
            [CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.RiskManager, CycleStep.RiskGuard, CycleStep.Recording],
            watching.Last!.Steps.Select(reached => reached.Step));

        // It says what it found as any cycle does: the plan that went on, what the Risk Guard
        // made of it, and how it ended. No entry was placed, and nothing says why: none was due.
        var tested = watching.Last.Findings!;

        Assert.Equal((CycleKind.Test, CycleOutcome.Approved), (watching.Last.Kind, watching.Last.Outcome));
        Assert.Equal(PlanAction.OpenLong, tested.GoesOn!.Action);
        Assert.Equal(GuardVerdict.Accepted, Assert.Single(tested.Checks).Verdict);
        Assert.Null(tested.NoEntry);
        Assert.DoesNotContain(cycles.Orders.Placed, placed => placed.CycleId == watching.Last.CycleId);

        // Both have ended, and are kept for a moment, each under its own id. Then neither is.
        Assert.Equal(2, progress.OfAgent(ada.Id, agent).Count(ended => ended.EndedAt is not null));

        cycles.Clock.Set(Quarter + RunningCycle.KeptAfterEnd);
        Assert.Empty(progress.OfAgent(ada.Id, agent));

        // Nothing of it was told to anyone but its user.
        Assert.Empty(graceFollows.Heard);
    }

    /// <summary>What the four roles of the team of a cycle do, in the order of the roles.</summary>
    private static RoleState[] StatesOf(RunningCycle cycle) => [.. cycle.Roles.Select(role => role.State)];

    /// <summary>
    /// What the four roles do, each with how many of its calls are over and how the last of
    /// them ended, in the order of the roles.
    /// </summary>
    private static (RoleState State, int Attempts, RoleCallOutcome? LastOutcome, RoleValidation? LastValidation)[] CallsOf(RunningCycle cycle) =>
        [.. cycle.Roles.Select(role => (role.State, role.Attempts, role.LastOutcome, role.LastValidation))];

    /// <summary>Asks for the cycle of an agent at every signal of its user, as a page does, and keeps what it saw last.</summary>
    private static Watched Watching(CyclesApplication cycles, Guid userId, Guid agentId, CycleKind kind = CycleKind.Scheduled) =>
        new(cycles.Application.LiveSignals, cycles.Application.CycleProgress, userId, agentId, kind);

    private sealed class Watched : IDisposable
    {
        private readonly IDisposable _following;
        private RunningCycle? _last;

        public Watched(ILiveSignals signals, ICycleProgress progress, Guid userId, Guid agentId, CycleKind kind)
        {
            _following = signals.Follow(
                userId,
                signals.Mark(),
                signal =>
                {
                    if (signal == new LiveSignal(LiveSubject.CycleStep, agentId)
                        && progress.OfAgent(userId, agentId).SingleOrDefault(running => running.Kind == kind) is { } running)
                    {
                        Volatile.Write(ref _last, running);
                    }
                });
        }

        public RunningCycle? Last => Volatile.Read(ref _last);

        public void Dispose() => _following.Dispose();
    }
}
