using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.RiskGuard;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// What a cycle has found is said in one shape, <see cref="CycleFindings"/>: by the cycle while
/// it runs, from memory (FR-NTF-2, FR-ANI-1), and from its record once it is stored (FR-CYC-10).
/// The two say the same of the same cycle, so a page shows a cycle in one way, whether it runs,
/// ended a moment ago, or was recorded long ago. See "The progress of a cycle" in docs/cycles.md.
/// </summary>
/// <remarks>
/// The cycles of the first test run the teams of agents of the database, and are recorded in the
/// database by the application itself. The models, the keys, and what places the orders are
/// stand-ins, and the exchange has all the market data. The other tests read records that they
/// make themselves, and need no database.
/// </remarks>
public class CycleFindingsTests
{
    private const string Ada = "ada@example.com";

    /// <summary>A close of a candle of 15 minutes, which is when the cycles of these tests run.</summary>
    private static readonly DateTimeOffset Quarter = new(2026, 11, 18, 10, 15, 0, TimeSpan.Zero);

    /// <summary>A plan to reverse a long position, which opens a short one.</summary>
    private static readonly string Reverse = TeamAnswers.Plan("reverse", stopLoss: 61000m, takeProfit: 56000m);

    /// <summary>
    /// The cycles of the test below: how each ends, what goes on of its plan, and what the Risk
    /// Guard checked, each check as its number, what its plan does, and its verdict.
    /// </summary>
    public static TheoryData<string, CycleOutcome, PlanAction?, string> Cycles => new()
    {
        { "a plan that the Risk Manager approves", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a plan that enters at a price", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a plan that the Risk Manager reduces", CycleOutcome.Reduced, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a plan that the Risk Manager vetoes", CycleOutcome.Vetoed, null, "" },
        { "a plan to hold", CycleOutcome.Hold, null, "" },
        { "a plan to close", CycleOutcome.Unreviewed, PlanAction.Close, "1 Close Accepted" },
        { "a plan to adjust protection", CycleOutcome.Unreviewed, PlanAction.AdjustProtection, "1 AdjustProtection Accepted" },
        { "a reverse that the Risk Guard rejects", CycleOutcome.Approved, PlanAction.Reverse, "1 Reverse Rejected, 2 Close Accepted" },
        { "a reverse whose decision is stale", CycleOutcome.Stale, PlanAction.Close, "1 Close Accepted" },
        { "a Strategist that gives no valid plan", CycleOutcome.NoDecision, null, "" },
        { "a Strategist whose first answer is rejected", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a Sentiment Analyst that gives no valid report", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a report that rests on live data", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "an entry that is not placed", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
        { "a test cycle", CycleOutcome.Approved, PlanAction.OpenLong, "1 OpenLong Accepted" },
    };

    [Theory]
    [MemberData(nameof(Cycles))]
    public async Task What_a_cycle_says_that_it_found_while_it_runs_is_what_its_record_reads_as(
        string what, CycleOutcome outcome, PlanAction? goesOn, string checks)
    {
        var holds = what is "a plan to close" or "a plan to adjust protection" or "a reverse that the Risk Guard rejects" or "a reverse whose decision is stale";
        var reverses = what.StartsWith("a reverse", StringComparison.Ordinal);

        using var cycles = new CyclesApplication(
            Quarter,
            storedAgents: true,
            buildsPackages: true,
            holdings: holds ? PlanAgents.Holding(PlanAgents.Long) : null,
            halt: new StandInHalt(what == "a reverse that the Risk Guard rejects"),
            further: RecordedByTheApplication);
        var application = cycles.Application;
        var cancellation = TestContext.Current.CancellationToken;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(
            ada.Id,
            Quarter.AddDays(-1),
            state: AgentState.Running,
            market: reverses ? Market.Futures : Market.Spot,
            team: what != "a report that rests on live data",
            timeframe: Timeframe.FifteenMinutes);

        switch (what)
        {
            case "a plan that enters at a price":
                cycles.Models.Says(Role.Strategist, TeamAnswers.Plan(entryType: "limit", entryPrice: 59900m));
                break;

            case "a plan that the Risk Manager reduces":
                cycles.Models.Says(Role.RiskManager, TeamAnswers.Review("reduce", riskFraction: 0.005m));
                break;

            case "a plan that the Risk Manager vetoes":
                cycles.Models.Says(Role.RiskManager, TeamAnswers.Review("veto"));
                break;

            case "a plan to hold":
                cycles.Models.Says(Role.Strategist, TeamAnswers.Hold);
                break;

            case "a plan to close":
                cycles.Models.Says(Role.Strategist, TeamAnswers.Close);
                break;

            case "a plan to adjust protection":
                cycles.Models.Says(Role.Strategist, TeamAnswers.Adjust);
                break;

            case "a reverse that the Risk Guard rejects":
                cycles.Models.Says(Role.Strategist, Reverse);
                break;

            case "a reverse whose decision is stale":
                // The Strategist answers one second later than the stale limit of 100 seconds.
                cycles.Models.Says(Role.Strategist, Reverse);
                cycles.Models.Hold(Role.Strategist);
                break;

            case "a Strategist that gives no valid plan":
                cycles.Models.Says(Role.Strategist, "This is no plan.", "Neither is this.");
                break;

            case "a Strategist whose first answer is rejected":
                // A plan that risks half of the equity is rejected, and the one after it is valid.
                cycles.Models.Says(Role.Strategist, TeamAnswers.Plan(riskFraction: 0.5m, rationale: "All in."));
                break;

            case "a Sentiment Analyst that gives no valid report":
                cycles.Models.Says(Role.SentimentAnalyst, "This is no report.", "Neither is this.");
                break;

            case "a report that rests on live data":
                // A team at a provider whose models are offered a live search, which they run.
                await application.GiveTeamAsync(ada.Id, agent, Quarter.AddDays(-1), "grok", "grok-test-model");
                break;

            case "an entry that is not placed":
                cycles.Orders.NoEntry = NoEntryReason.Margin;
                break;

            default:
                break;
        }

        if (what == "a test cycle")
        {
            var tested = await application.TestCycles.RunAsync(ada.Id, agent, cancellation).WaitAsync(TimeSpan.FromSeconds(30), cancellation);

            Assert.Equal(TestCycleOutcome.Recorded, tested.Outcome);
        }
        else
        {
            var run = cycles.RunAsync(Quarter);

            if (what == "a reverse whose decision is stale")
            {
                await cycles.Models.StartedAsync(Role.Strategist);
                cycles.Clock.Set(Quarter.AddSeconds(101));
                cycles.Models.Release(Role.Strategist);
            }

            await run.Within();
        }

        // The cycle has ended, and is kept for a moment with what it found while it ran.
        var said = Assert.Single(application.CycleProgress.OfAgent(ada.Id, agent));

        Assert.NotNull(said.EndedAt);
        Assert.NotNull(said.Findings);

        // Its record is in the database, stored by the application, and read as its user reads it.
        var record = await application.RecordedCycles.FindAsync(ada.Id, agent, said.CycleId, cancellation);

        Assert.NotNull(record);

        var read = CycleFindings.Of(record);

        // The two say the same: every result as it was validated, the plan that went on, every
        // check with every rule and its size, and why no entry was placed.
        Assert.Equal(FindingsText.Of(read), FindingsText.Of(said.Findings));
        Assert.Equal(record.Outcome, said.Outcome);
        Assert.Equal(what == "a test cycle" ? CycleKind.Test : CycleKind.Scheduled, record.Kind);

        // And what they say is the cycle of this test, and no empty shape twice.
        Assert.Equal(outcome, record.Outcome);
        Assert.Equal(goesOn, read.GoesOn?.Action);
        Assert.Equal(checks, string.Join(", ", read.Checks.Select(check => $"{check.Sequence} {check.Action} {check.Verdict}")));
        Assert.NotNull(read.Market);
        Assert.Equal(what != "a Sentiment Analyst that gives no valid report", read.Sentiment is not null);
        Assert.Equal(what != "a Strategist that gives no valid plan", read.Plan is not null);
        Assert.Equal(
            outcome is CycleOutcome.Approved or CycleOutcome.Reduced or CycleOutcome.Vetoed,
            read.Review is not null);
        Assert.All(read.Checks, check => Assert.Equal(Enum.GetValues<GuardRule>(), check.Rules.Select(rule => rule.Rule)));

        switch (what)
        {
            case "a plan that the Risk Manager approves":
                // The size of the order, with the prices that it follows from: the price that
                // the symbol last traded at, and the stop-loss of the plan.
                Assert.Equal(
                    (0.01m, 1, StandInMarket.LastPrice, 59000m),
                    (read.Checks[0].Quantity, read.Checks[0].Leverage, read.Checks[0].EntryPrice, read.Checks[0].StopLoss));
                Assert.False(read.Sentiment!.LiveData);
                Assert.Null(read.NoEntry);
                break;

            case "a plan that enters at a price":
                // 1 percent of 1000 over the 900 from the price of the entry to the stop-loss.
                Assert.Equal((0.011m, 59900m, 59000m), (read.Checks[0].Quantity, read.Checks[0].EntryPrice, read.Checks[0].StopLoss));
                break;

            case "a plan that the Risk Manager reduces":
                // The plan as it was planned, and what goes on of it: the same, with less risk.
                Assert.Equal((0.01m, 0.005m, 0.005m), (read.Plan!.RiskFraction, read.Review!.RiskFraction, read.GoesOn!.RiskFraction));
                Assert.Equal(read.Plan.ButForItsRisk(), read.GoesOn.ButForItsRisk());
                Assert.Equal(0.005m, read.Checks[0].Quantity);
                break;

            case "a plan to adjust protection":
                // The stop-loss that the plan moves the protection to. It opens nothing, so no order is sized.
                Assert.Equal((null, null, null, 60500m), (read.Checks[0].Quantity, read.Checks[0].Leverage, read.Checks[0].EntryPrice, read.Checks[0].StopLoss));
                break;

            case "a reverse that the Risk Guard rejects":
                // The reverse was checked with its stop-loss and the size of what it would
                // open. Its close alone names no stop-loss, and has no order of its own to size.
                Assert.Equal(
                    [(0.01m, 1, StandInMarket.LastPrice, 61000m), (null, null, null, null)],
                    read.Checks.Select(check => (check.Quantity, check.Leverage, check.EntryPrice, check.StopLoss)));
                break;

            case "a reverse whose decision is stale":
                // The plan stays the reverse that was planned. Its close alone went on, and was not reviewed.
                Assert.Equal((PlanAction.Reverse, null, null), (read.Plan!.Action, read.GoesOn!.StopLoss, read.Checks[0].StopLoss));
                break;

            case "a Strategist whose first answer is rejected":
                // The plan is that of the call that was valid, and nothing of the one before it.
                Assert.Equal(
                    [(1, RoleValidation.Rejected), (2, RoleValidation.Valid)],
                    record.Calls.Where(call => call.Role == Role.Strategist).Select(call => (call.Attempt, call.Validation)));
                Assert.Equal((0.01m, "A pullback into support, with the trend."), (read.Plan!.RiskFraction, read.Plan.Rationale));
                break;

            case "a report that rests on live data":
                Assert.True(read.Sentiment!.LiveData);
                break;

            case "an entry that is not placed":
                Assert.Equal(NoEntryReason.Margin, read.NoEntry);
                break;

            default:
                break;
        }
    }

    [Fact]
    public void The_results_of_a_record_are_those_of_its_valid_calls_and_of_no_other()
    {
        // The first answer of the Sentiment Analyst was rejected, though it reads as a report,
        // and its second was valid, with two searches that the provider ran. The Risk Manager
        // was called for a plan that holds, which no cycle does: its review is of no plan
        // that is reviewed, and is read all the same, as what its call recorded.
        var record = Record(
            CycleOutcome.Hold,
            [
                Call(Role.MarketAnalyst, TeamAnswers.MarketReport),
                Call(
                    Role.SentimentAnalyst,
                    """{"bias":"bearish","notableEvents":[],"confidence":7,"liveDataAvailable":false,"rationale":"Too sure."}""",
                    RoleValidation.Rejected,
                    liveSearches: 0),
                Call(Role.SentimentAnalyst, TeamAnswers.Sentiment, attempt: 2, liveSearches: 2),
                Call(Role.Strategist, TeamAnswers.Hold),
                Call(Role.RiskManager, TeamAnswers.Review()),
            ]);

        var found = CycleFindings.Of(record);

        Assert.Equal((Bias.Bullish, 2), (found.Market!.Bias, found.Market.KeyLevels.Count));
        Assert.Equal((Bias.Neutral, 0.6m, true), (found.Sentiment!.Read.Bias, found.Sentiment.Read.Confidence, found.Sentiment.LiveData));
        Assert.Equal((PlanAction.Hold, null, null), (found.Plan!.Action, found.Plan.EntryType, found.Plan.RiskFraction));
        Assert.Equal(ReviewVerdict.Approve, found.Review!.Verdict);

        // A plan that holds goes nowhere, whatever was made of it.
        Assert.Null(found.GoesOn);
        Assert.Empty(found.Checks);

        // A call that offered no search says nothing of searches: its report rests on no live data.
        var unmarked = CycleFindings.Of(Record(CycleOutcome.Hold, [Call(Role.SentimentAnalyst, TeamAnswers.Sentiment)]));

        Assert.False(unmarked.Sentiment!.LiveData);
    }

    [Fact]
    public void A_record_whose_calls_are_kept_no_longer_says_its_checks_and_why_it_placed_no_entry_and_no_result()
    {
        // The calls of a cycle are deleted before the cycle is (NFR-DAT-5): its record then
        // has its checks, and what its row says.
        var accepted = GuardCheck.Of(GuardCases.OpenLong);
        var record = Record(
            CycleOutcome.Approved,
            calls: [],
            checks: [Check(1, PlanAction.OpenLong, accepted)],
            noEntry: NoEntryReason.QuoteBalance);

        var found = CycleFindings.Of(record);

        Assert.Null(found.Market);
        Assert.Null(found.Sentiment);
        Assert.Null(found.Plan);
        Assert.Null(found.Review);
        Assert.Null(found.GoesOn);
        Assert.Equal(NoEntryReason.QuoteBalance, found.NoEntry);

        // The check is as it was stored, with the size and the price that it was computed at.
        // The stop-loss was the plan's, which is not there to read.
        var check = Assert.Single(found.Checks);

        Assert.Equal((1, PlanAction.OpenLong, GuardVerdict.Accepted), (check.Sequence, check.Action, check.Verdict));
        Assert.Equal(accepted.Rules, check.Rules);
        Assert.Equal((0.01m, 1, 60000m, null), (check.Quantity, check.Leverage, check.EntryPrice, check.StopLoss));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("This is no JSON.")]
    [InlineData("[1, 2]")]
    [InlineData("12")]
    [InlineData("{}")]
    [InlineData("""{"bias":"sideways","keyLevels":[],"volatility":"normal","notableEvents":[],"confidence":0.5,"liveDataAvailable":true,"action":"wait","verdict":"maybe","entryType":null,"entryPrice":null,"stopLoss":null,"takeProfit":null,"riskFraction":null,"rationale":"A member that there is none of."}""")]
    [InlineData("""{"bias":"bullish","keyLevels":[{"price":"high","kind":"support"}],"volatility":"normal","notableEvents":[7],"confidence":"sure","liveDataAvailable":"yes","action":"3","verdict":"0","entryType":"market","entryPrice":"low","stopLoss":null,"takeProfit":null,"riskFraction":null,"rationale":"Values of the wrong kind."}""")]
    [InlineData("""{"bias":"bullish","keyLevels":[],"volatility":"normal","notableEvents":[],"confidence":0.5,"liveDataAvailable":true,"action":"hold","verdict":"approve","entryType":null,"entryPrice":null,"stopLoss":null,"takeProfit":null,"riskFraction":null}""")]
    public void What_does_not_read_as_a_result_is_none_and_nothing_throws(string? result)
    {
        // A row that says that its answer was valid, and holds what no validation left there.
        var record = Record(
            CycleOutcome.Approved,
            [.. Enum.GetValues<Role>().Select(role => Call(role, result))],
            checks: [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong))]);

        var found = CycleFindings.Of(record);

        Assert.Null(found.Market);
        Assert.Null(found.Sentiment);
        Assert.Null(found.Plan);
        Assert.Null(found.Review);
        Assert.Null(found.GoesOn);
        Assert.Single(found.Checks);
    }

    /// <summary>
    /// The plan of a record, its review where it has one, and its outcome, with what went on of
    /// the plan: what it does and the fraction that it risks, or nothing.
    /// </summary>
    public static TheoryData<string, string, string?, CycleOutcome, PlanAction?, decimal?> WhatWentOn => new()
    {
        { "approved", TeamAnswers.Plan(), TeamAnswers.Review(), CycleOutcome.Approved, PlanAction.OpenLong, 0.01m },
        { "reduced", TeamAnswers.Plan(), TeamAnswers.Review("reduce", 0.005m), CycleOutcome.Reduced, PlanAction.OpenLong, 0.005m },
        { "vetoed", TeamAnswers.Plan(), TeamAnswers.Review("veto"), CycleOutcome.Vetoed, null, null },
        { "not reviewed", TeamAnswers.Plan(), null, CycleOutcome.NoDecision, null, null },
        { "stale before it was reviewed", TeamAnswers.Plan(), null, CycleOutcome.Stale, null, null },
        { "stale after it was approved", TeamAnswers.Plan(), TeamAnswers.Review(), CycleOutcome.Stale, null, null },
        { "a reverse that is stale", TeamAnswers.Plan("reverse", stopLoss: 61000m, takeProfit: 56000m), null, CycleOutcome.Stale, PlanAction.Close, null },
        { "a reverse that was approved", TeamAnswers.Plan("reverse", stopLoss: 61000m, takeProfit: 56000m), TeamAnswers.Review(), CycleOutcome.Approved, PlanAction.Reverse, 0.01m },
        { "a hold", TeamAnswers.Hold, null, CycleOutcome.Hold, null, null },
        { "a close", TeamAnswers.Close, null, CycleOutcome.Unreviewed, PlanAction.Close, null },
        { "an adjustment", TeamAnswers.Adjust, null, CycleOutcome.Unreviewed, PlanAction.AdjustProtection, null },

        // An error or a stop ended the cycle once its team had decided: its record does not
        // say the decision, and what went on is what the plan and the review make.
        { "approved, and then an error", TeamAnswers.Plan(), TeamAnswers.Review(), CycleOutcome.Failed, PlanAction.OpenLong, 0.01m },
        { "reduced, and then stopped", TeamAnswers.Plan(), TeamAnswers.Review("reduce", 0.005m), CycleOutcome.Stopped, PlanAction.OpenLong, 0.005m },
        { "stopped while it was reviewed", TeamAnswers.Plan(), null, CycleOutcome.Stopped, null, null },

        // A row that no cycle of the application records: a review that reduces to more risk
        // than was planned is no review of the plan, and nothing goes on without one.
        { RaisesTheRisk, TeamAnswers.Plan(), TeamAnswers.Review("reduce", 0.5m), CycleOutcome.Reduced, null, null },
    };

    private const string RaisesTheRisk = "reviewed to more risk than was planned";

    [Theory]
    [MemberData(nameof(WhatWentOn))]
    public void What_went_on_of_the_plan_of_a_record_is_what_its_outcome_says_of_it(
        string what, string plan, string? review, CycleOutcome outcome, PlanAction? goesOn, decimal? risked)
    {
        List<RoleCallView> calls = [Call(Role.Strategist, plan)];

        if (review is not null)
        {
            calls.Add(Call(Role.RiskManager, review));
        }

        var found = CycleFindings.Of(Record(outcome, calls));

        Assert.True(
            (found.GoesOn?.Action, found.GoesOn?.RiskFraction) == (goesOn, risked),
            $"Of a plan that was {what}, {found.GoesOn?.Action.ToString() ?? "nothing"} went on at a risk of {found.GoesOn?.RiskFraction}.");

        // The plan itself is as it was planned, whatever became of it, and the review is read
        // where it is one of that plan.
        Assert.NotNull(found.Plan);
        Assert.Equal(review is not null && what != RaisesTheRisk, found.Review is not null);

        if (found.GoesOn is { } wentOn && wentOn.Action == found.Plan.Action)
        {
            Assert.Equal(found.Plan.ButForItsRisk(), wentOn.ButForItsRisk());
        }
    }

    /// <summary>What a call recorded as the valid answer of a role, which is inside its schema or its ranges no longer.</summary>
    public static TheoryData<Role, string, string> OutsideTheRanges => new()
    {
        { Role.MarketAnalyst, "a key level at a price that is none", """{"bias":"bullish","keyLevels":[{"price":-5,"kind":"support"}],"volatility":"normal","rationale":"Below nothing."}""" },
        { Role.MarketAnalyst, "a rationale that says nothing", """{"bias":"bullish","keyLevels":[],"volatility":"normal","rationale":" "}""" },
        { Role.MarketAnalyst, "a field that the schema does not define", """{"bias":"bullish","keyLevels":[],"volatility":"normal","rationale":"Sure.","conviction":0.9}""" },
        { Role.SentimentAnalyst, "a confidence above 1", """{"bias":"bearish","notableEvents":[],"confidence":7,"liveDataAvailable":false,"rationale":"Too sure."}""" },
        { Role.Strategist, "a risk fraction above the whole of an equity", TeamAnswers.Plan(riskFraction: 1.5m) },
        { Role.Strategist, "a stop-loss that is no price", TeamAnswers.Plan(stopLoss: -59000m) },
        { Role.Strategist, "an entry with no stop-loss", TeamAnswers.Plan(stopLoss: null) },
        { Role.Strategist, "a hold that names a stop-loss", TeamAnswers.Plan("hold", entryType: null, takeProfit: null, riskFraction: null) },
        { Role.RiskManager, "a reduction to more risk than was planned", TeamAnswers.Review("reduce", 0.5m) },
        { Role.RiskManager, "a reduction that names no fraction", TeamAnswers.Review("reduce") },
        { Role.RiskManager, "an approval that names a fraction", TeamAnswers.Review("approve", 0.005m) },
    };

    [Theory]
    [MemberData(nameof(OutsideTheRanges))]
    public void A_result_that_is_read_back_is_held_again_to_its_schema_and_its_ranges(Role role, string what, string recorded)
    {
        // The row says that the answer was valid. What reads it back is what validates an
        // answer, and it makes no result of what is outside the schema or the ranges: so
        // whatever holds a result holds an answer that is inside both (NFR-SEC-7).
        var found = CycleFindings.Of(Record(
            CycleOutcome.Approved,
            [.. Enum.GetValues<Role>().Select(called => Call(called, called == role ? recorded : TeamAnswers.Of(called)))]));

        object? read = role switch
        {
            Role.MarketAnalyst => found.Market,
            Role.SentimentAnalyst => found.Sentiment,
            Role.Strategist => found.Plan,
            _ => found.Review,
        };

        Assert.True(read is null, $"A result was made of {what}.");

        // The results of the other roles are read as ever, but for a review, which is of a plan.
        Assert.Equal(role != Role.MarketAnalyst, found.Market is not null);
        Assert.Equal(role != Role.SentimentAnalyst, found.Sentiment is not null);
        Assert.Equal(role != Role.Strategist, found.Plan is not null);
        Assert.Equal(role is Role.MarketAnalyst or Role.SentimentAnalyst, found.Review is not null);
    }

    [Fact]
    public void A_plan_that_is_read_back_is_not_held_again_to_what_its_agent_held_then()
    {
        // What a plan may do for its agent was asked when it was validated, of the agent as its
        // prompt stated it: its market, its position, and its limits (FR-CYC-4 to FR-CYC-7).
        // The call does not keep them, so they are not asked again: a plan to open short reads
        // as one whatever market its agent is on now, and so does a plan to close, and a plan
        // that risks more than an agent of these tests may.
        string[] plans =
        [
            TeamAnswers.Plan("open_short", stopLoss: 61000m, takeProfit: 56000m),
            TeamAnswers.Plan("reverse", stopLoss: 61000m, takeProfit: 56000m),
            TeamAnswers.Close,
            TeamAnswers.Adjust,
            TeamAnswers.Plan(riskFraction: 0.5m),
        ];

        Assert.Equal(
            [
                (PlanAction.OpenShort, 0.01m),
                (PlanAction.Reverse, 0.01m),
                (PlanAction.Close, null),
                (PlanAction.AdjustProtection, null),
                (PlanAction.OpenLong, 0.5m),
            ],
            plans
                .Select(plan => CycleFindings.Of(Record(CycleOutcome.Approved, [Call(Role.Strategist, plan)])).Plan!)
                .Select(plan => (plan.Action, plan.RiskFraction)));
    }

    [Fact]
    public void A_check_says_the_stop_loss_of_the_plan_that_was_checked_and_the_close_of_a_reverse_names_none()
    {
        // A reverse that the Risk Guard rejected while a global halt was on, and its close
        // alone, which it accepted: the two checks of the cycle, as they are stored.
        var reverse = GuardCheck.Of(GuardCases.Reverse with { GlobalHalt = true });
        var close = GuardCheck.Of(GuardCases.Close);

        var found = CycleFindings.Of(Record(
            CycleOutcome.Approved,
            [Call(Role.Strategist, Reverse), Call(Role.RiskManager, TeamAnswers.Review())],

            // Whatever order they are read in, they are said in their own.
            checks: [Check(2, PlanAction.Close, close), Check(1, PlanAction.Reverse, reverse)]));

        Assert.Equal(PlanAction.Reverse, found.GoesOn!.Action);
        Assert.Equal(
            [
                (1, PlanAction.Reverse, GuardVerdict.Rejected, 0.02m, 2, 60000m, 61000m),
                (2, PlanAction.Close, GuardVerdict.Accepted, null, null, null, null),
            ],
            found.Checks.Select(check => (check.Sequence, check.Action, check.Verdict, check.Quantity, check.Leverage, check.EntryPrice, check.StopLoss)));
        Assert.Equal([reverse.Rules, close.Rules], found.Checks.Select(check => check.Rules));
    }

    /// <summary>
    /// The records of the cycles are stored by the application, in the database: the stand-in
    /// that keeps them in memory, which is registered with the other stand-ins of a team, is
    /// taken away again, so that the application's own stands behind the interface.
    /// </summary>
    private static void RecordedByTheApplication(IServiceCollection services)
    {
        var standIn = services.Last(service => service.ServiceType == typeof(ICycleRecords));

        Assert.IsType<StandInCycleRecords>(standIn.ImplementationInstance);
        Assert.True(services.Remove(standIn));
        Assert.Contains(services, service => service.ServiceType == typeof(ICycleRecords));
    }

    /// <summary>The record of a cycle, as its user reads it, with the calls and the checks that the test names.</summary>
    private static CycleRecord Record(
        CycleOutcome outcome,
        IReadOnlyList<RoleCallView> calls,
        IReadOnlyList<RiskCheckView>? checks = null,
        NoEntryReason? noEntry = null) =>
        new(
            Guid.CreateVersion7(),
            Quarter,
            TradingMode.Demo,
            Quarter.AddSeconds(2),
            Quarter.AddSeconds(40),
            outcome,
            DataPackage: null,
            calls,
            checks ?? [],
            Orders: [],
            noEntry);

    /// <summary>A call of a role as its user reads it: unless the test says otherwise, one whose answer was valid.</summary>
    private static RoleCallView Call(
        Role role, string? result, RoleValidation validation = RoleValidation.Valid, int attempt = 1, int? liveSearches = null) =>
        new(
            role,
            attempt,
            "Claude",
            StoredAgentRows.TeamModel,
            ModelName: null,
            Templates: [],
            Quarter.AddSeconds(3 + attempt),
            LatencyMs: 1500,
            InputTokens: 1200,
            OutputTokens: 150,
            liveSearches,
            RoleCallOutcome.Succeeded,
            validation,
            Rejection: validation == RoleValidation.Rejected ? "confidence: OutOfRange" : null,
            result);

    /// <summary>A check of the Risk Guard as its user reads it, with what the check made of its plan.</summary>
    private static RiskCheckView Check(int sequence, PlanAction action, GuardResult result) =>
        new(
            Guid.CreateVersion7(),
            Quarter,
            TradingMode.Demo,
            sequence,
            action,
            Quarter.AddSeconds(39),
            result.Verdict,
            result.Size?.Quantity,
            result.Size?.Leverage,
            result.Rules,
            EntryPrice: result.EntryPrice);
}

/// <summary>
/// What a cycle found, written out value by value, so that a test can say that two findings say
/// the same: a record with a list in it is equal to no other by itself. A number is written
/// without the zeros that it ends with, which the database may keep or drop.
/// </summary>
internal static class FindingsText
{
    private static readonly JsonSerializerOptions Options = new()
    {
        WriteIndented = true,
        Converters = { new JsonStringEnumConverter(), new Exact() },
    };

    /// <summary>The findings as text: every value of every result, of the plan that went on, and of every check.</summary>
    public static string Of(CycleFindings? findings) => JsonSerializer.Serialize(findings, Options);

    private sealed class Exact : JsonConverter<decimal>
    {
        public override decimal Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
            throw new NotSupportedException("The findings are written, and not read.");

        public override void Write(Utf8JsonWriter writer, decimal value, JsonSerializerOptions options) =>
            writer.WriteRawValue(value.ToString("G29", CultureInfo.InvariantCulture));
    }
}
