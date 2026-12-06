using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.RiskGuard;
using Ecnanib.WebUi.Layout;
using Ecnanib.WebUi.Live;
using Ecnanib.WebUi.Pages;
using Ecnanib.WebUi.Pages.Agents;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// The agent screen shows the team at work as a desk (FR-ANI-1, FR-RPT-2): six stations, the
/// wires between them, the marks of the rules of the Risk Guard, and the ticket that carries the
/// plan from the Strategist to the exchange. <see cref="DeskBuilder"/> makes the desk from what a
/// cycle says of itself while it runs, and from its record once it has ended, and the two say the
/// same of a cycle. See docs/agent-screen.md.
/// </summary>
/// <remarks>
/// Nothing here runs a cycle, and nothing needs a database: a test says what a cycle has found
/// so far, as <see cref="ICycleProgress"/> says it, or hands over a record that it made itself.
/// The results of the roles are read from answers as the models of the tests give them, by what
/// validates an answer. The candle of the cycles closed at nine in the morning of 24 November
/// 2026, UTC.
/// </remarks>
public class DeskBuilderTests
{
    private const string AtRest = "MA-ST:idle SA-ST:idle ST-RM:idle RM-RG:idle RG-EX:idle";

    private static readonly DateTimeOffset Close = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    private static readonly int Rules = Enum.GetValues<GuardRule>().Length;

    /// <summary>A team whose roles are each at a provider of their own, as a new agent starts.</summary>
    private static readonly IReadOnlyList<LiveRole> Team =
    [
        new(Role.MarketAnalyst, "gpt-test-model", "gpt", "gpt-test-model"),
        new(Role.SentimentAnalyst, "grok-test-model", "grok", "grok-test-model"),
        new(Role.Strategist, "gemini-test-model", "gemini", "gemini-test-model"),
        new(Role.RiskManager, "claude-test-model", "claude", "claude-test-model"),
    ];

    private static readonly DeskAgent OnSpot = new("BTCUSDT", "BTC", Market.Spot, TradingMode.Demo, Timeframe.OneHour, Runs: true);

    private static readonly DeskAgent OnFutures = OnSpot with { Market = Market.Futures, Mode = TradingMode.Live };

    private static readonly CycleFindings Nothing = new(null, null, null, null, null, [], null);

    [Fact]
    public void A_desk_with_no_cycle_on_it_names_its_six_stations_and_says_whether_the_team_works_at_the_next_close()
    {
        var desk = DeskBuilder.Of(Team, OnSpot, cycle: null, PageTimes.Utc);

        // The four roles in the order that they work in, each with its model and the provider
        // of the model, then the Risk Guard and the exchange, which are no models and say so.
        Assert.Equal(
            [
                new DeskStation("MA", "Market Analyst", StationState.Idle, "Waiting for the next candle close.", "gpt", "gpt-test-model"),
                new DeskStation("SA", "Sentiment Analyst", StationState.Idle, "Waiting for the next candle close.", "grok", "grok-test-model"),
                new DeskStation("ST", "Strategist", StationState.Idle, string.Empty, "gemini", "gemini-test-model"),
                new DeskStation("RM", "Risk Manager", StationState.Idle, string.Empty, "claude", "claude-test-model"),
                new DeskStation("RG", "Risk Guard", StationState.Idle, string.Empty, Note: "Fixed rules, not AI"),
                new DeskStation("EX", "Exchange", StationState.Idle, string.Empty, Note: "Binance Spot, Demo"),
            ],
            desk.Stations);

        // Nothing has passed a wire, no rule was asked, and no ticket lies on the desk.
        Assert.Equal(AtRest, desk.Wires);
        Assert.Empty(desk.Rules);
        Assert.Null(desk.Ticket);
        Assert.Equal("No ticket on the desk", desk.Dock);

        // An agent that does not run waits for no close. The exchange says the market and the
        // mode that the orders of the agent go to (FR-BIN-11).
        var stopped = DeskBuilder.Of(Team, OnFutures with { Runs = false }, cycle: null, PageTimes.Utc);

        Assert.Equal(["Not running.", "Not running.", string.Empty, string.Empty, string.Empty, string.Empty], stopped.Stations.Select(station => station.Says));
        Assert.Equal("Binance Futures, Live", stopped.Stations[5].Note);

        // A role that was given no model says so in place of one, and has no mark of a provider.
        var incomplete = DeskBuilder.Of([Team[0], new LiveRole(Role.SentimentAnalyst, null), Team[2]], OnSpot, cycle: null, PageTimes.Utc);

        Assert.Equal(
            [("gpt", "gpt-test-model", null), (null, null, "No model chosen"), ("gemini", "gemini-test-model", null), (null, null, "No model chosen")],
            incomplete.Stations.Take(4).Select(station => (station.Provider, station.Model, station.Note)));
    }

    [Fact]
    public void The_desk_of_a_cycle_that_runs_shows_each_step_as_the_cycle_comes_to_it()
    {
        // A plan to open a long position on Futures that the Risk Manager approves, the Risk
        // Guard accepts, and the exchange takes: what its record will say, said step by step.
        var found = CycleFindings.Of(Record(
            CycleOutcome.Approved,
            [
                Call(Role.MarketAnalyst, TeamAnswers.MarketReport),
                Call(Role.SentimentAnalyst, TeamAnswers.Sentiment, liveSearches: 2),
                Call(Role.Strategist, TeamAnswers.Plan(riskFraction: 0.02m)),
                Call(Role.RiskManager, TeamAnswers.Review()),
            ],
            [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLongOnFutures))]));

        DeskView Desk(CycleStep at, CycleFindings said, params RoleProgress[] roles) =>
            DeskBuilder.Of(Team, OnFutures, DeskBuilder.Of(Running(UpTo(at), said, roles)), PageTimes.Utc);

        // Before a model is called, nothing is said and nothing lies on the desk: the two
        // analysts say when the team works next only while no cycle is on the desk.
        var settling = Desk(CycleStep.Settling, Nothing);

        Assert.Equal("MA:Idle SA:Idle ST:Idle RM:Idle RG:Idle EX:Idle", StatesOf(settling));
        Assert.All(settling.Stations, station => Assert.Equal(string.Empty, station.Says));
        Assert.Equal((AtRest, null), (settling.Wires, settling.Ticket));

        // The two analysts are called at the same time, and each says what it does.
        var analysts = Desk(CycleStep.Analysts, Nothing, Doing(Role.MarketAnalyst), Doing(Role.SentimentAnalyst));

        Assert.Equal("MA:Working SA:Working ST:Idle RM:Idle RG:Idle EX:Idle", StatesOf(analysts));
        Assert.Equal(("Reading the market.", "Reading the news and the mood."), (analysts.Stations[0].Says, analysts.Stations[1].Says));
        Assert.Equal(AtRest, analysts.Wires);

        // One is done, and says what it found, in its own words. The other gave no valid
        // answer, and is called once more (FR-TEAM-9).
        var oneDone = Desk(
            CycleStep.Analysts,
            Nothing with { Market = found.Market },
            Done(Role.MarketAnalyst),
            new RoleProgress(Role.SentimentAnalyst, RoleState.Working, Attempts: 1, RoleCallOutcome.TimedOut));

        Assert.Equal("MA:Done SA:Working ST:Idle RM:Idle RG:Idle EX:Idle", StatesOf(oneDone));
        Assert.Equal(
            ("Bullish, normal volatility. Higher lows above the 50-period average.", "No valid answer. Asking once more."),
            (oneDone.Stations[0].Says, oneDone.Stations[1].Says));

        // The Strategist is given both reports: something passes the two wires that lead to it.
        // The report of the Sentiment Analyst rests on live data, so it says how sure it is.
        var analysed = Nothing with { Market = found.Market, Sentiment = found.Sentiment };
        var planning = Desk(CycleStep.Strategist, analysed, Done(Role.MarketAnalyst), Done(Role.SentimentAnalyst), Doing(Role.Strategist));

        Assert.Equal("MA:Done SA:Done ST:Working RM:Idle RG:Idle EX:Idle", StatesOf(planning));
        Assert.Equal(
            ("Neutral, confidence 0.60. Mixed headlines, with no clear lead.", "Writing a plan."), (planning.Stations[1].Says, planning.Stations[2].Says));
        Assert.Equal("MA-ST:flow SA-ST:flow ST-RM:idle RM-RG:idle RG-EX:idle", planning.Wires);
        Assert.Null(planning.Ticket);

        // Its plan is a ticket, which lies with the Strategist: what the plan does, what it is
        // for, and its prices, with the share of the equity that it risks. It has no stamp yet.
        var planned = analysed with { Plan = found.Plan };
        var written = Desk(CycleStep.Strategist, planned, Done(Role.MarketAnalyst), Done(Role.SentimentAnalyst), Done(Role.Strategist));
        DeskCell[] cells = [new("ENT", "MARKET"), new("SL", "59000"), new("TP", "64000"), new("RISK", "×0.02")];

        Assert.Equal("MA:Done SA:Done ST:Done RM:Idle RG:Idle EX:Idle", StatesOf(written));
        Assert.Equal("A pullback into support, with the trend.", written.Stations[2].Says);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:idle RM-RG:idle RG-EX:idle", written.Wires);
        Assert.Equal(("ST", "OPEN LONG", "BTCUSDT 1H 09:00", null, false), Placed(written.Ticket));
        Assert.Equal(cells, written.Ticket!.Cells);
        Assert.Equal("The ticket is with the Strategist", written.Dock);

        // The Risk Manager takes it up, and reviews it.
        RoleProgress[] three = [Done(Role.MarketAnalyst), Done(Role.SentimentAnalyst), Done(Role.Strategist)];
        var reviewing = Desk(CycleStep.RiskManager, planned, [.. three, Doing(Role.RiskManager)]);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Working RG:Idle EX:Idle", StatesOf(reviewing));
        Assert.Equal("Reviewing the plan.", reviewing.Stations[3].Says);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:flow RM-RG:idle RG-EX:idle", reviewing.Wires);
        Assert.Equal(("RM", "OPEN LONG", "BTCUSDT 1H 09:00", null, false), Placed(reviewing.Ticket));
        Assert.Equal("The ticket is with the Risk Manager", reviewing.Dock);

        // It approves, which it stamps on the ticket, and says with its reasons.
        var reviewed = planned with { Review = found.Review, GoesOn = found.GoesOn };
        RoleProgress[] four = [.. three, Done(Role.RiskManager)];
        var approved = Desk(CycleStep.RiskManager, reviewed, four);

        Assert.Equal("Approved. The stop is beyond the level.", approved.Stations[3].Says);
        Assert.Equal(("RM", "OPEN LONG", "BTCUSDT 1H 09:00", "Approved", false), Placed(approved.Ticket));
        Assert.Equal(Tone.Info, approved.Ticket!.StampTone);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:idle RG-EX:idle", approved.Wires);

        // The Risk Guard applies its rules: no mark of a rule before it has.
        var checking = Desk(CycleStep.RiskGuard, reviewed, four);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Working EX:Idle", StatesOf(checking));
        Assert.Equal("Checking the rules.", checking.Stations[4].Says);
        Assert.Empty(checking.Rules);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:flow RG-EX:idle", checking.Wires);
        Assert.Equal(("RG", "OPEN LONG", "BTCUSDT 1H 09:00", "Approved", false), Placed(checking.Ticket));
        Assert.Equal("The ticket is with the Risk Guard", checking.Dock);

        // Every rule held: each has its mark, the station says what they came to with the
        // size that the system computed, and the ticket has that size and its leverage, and
        // the stamp of the Risk Guard.
        var cleared = Desk(CycleStep.RiskGuard, found, four);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Idle", StatesOf(cleared));
        Assert.Equal($"All {Rules} rules passed. Size 0.02 BTC at 2x.", cleared.Stations[4].Says);
        Assert.Equal(Rules, cleared.Rules.Count);
        Assert.DoesNotContain(cleared.Rules, rule => rule.Passed == false);
        Assert.Equal([.. cells, new("QTY", "0.02"), new("LEV", "2x")], cleared.Ticket!.Cells);
        Assert.Equal(("Cleared", Tone.Good), (cleared.Ticket.Stamp, cleared.Ticket.StampTone));
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:idle", cleared.Wires);

        // The orders go to the exchange, and the ticket with them.
        var sending = Desk(CycleStep.Orders, found, four);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Working", StatesOf(sending));
        Assert.Equal("Sending.", sending.Stations[5].Says);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:flow", sending.Wires);
        Assert.Equal(("EX", "OPEN LONG", "BTCUSDT 1H 09:00", "Cleared", false), Placed(sending.Ticket));
        Assert.Equal("The ticket is at the exchange", sending.Dock);

        // They are placed while the cycle is recorded: the ticket is stamped as sent.
        var recording = Desk(CycleStep.Recording, found, four);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Done", StatesOf(recording));
        Assert.Equal("Done.", recording.Stations[5].Says);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:on", recording.Wires);
        Assert.Equal(("EX", "OPEN LONG", "BTCUSDT 1H 09:00", "Sent", false), Placed(recording.Ticket));
        Assert.Equal(Tone.Good, recording.Ticket!.StampTone);

        // The cycle has ended: the stations say what they said, and the ticket leaves the
        // desk, lifted off as one that was sent.
        var ended = DeskBuilder.Of(
            Team, OnFutures, DeskBuilder.Of(Running(UpTo(CycleStep.Recording), found, four, CycleOutcome.Approved, endedAt: Close.AddSeconds(40))), PageTimes.Utc);

        Assert.Equal(recording.Stations, ended.Stations);
        Assert.Equal(recording.Wires, ended.Wires);
        Assert.Equal((string.Empty, "OPEN LONG", "BTCUSDT 1H 09:00", "Sent", false), Placed(ended.Ticket));
        Assert.Equal("No ticket on the desk", ended.Dock);

        // A ticket is told from the ticket of another cycle by the cycle that it is of.
        Assert.Equal(recording.Ticket.Id, ended.Ticket!.Id);
    }

    [Fact]
    public void A_role_that_gave_no_valid_result_says_so_and_what_follows_it_is_not_asked()
    {
        // The Sentiment Analyst gives no valid report, also when it is called once more: the
        // cycle goes on without sentiment, which its station says (FR-TEAM-9).
        var withoutSentiment = Record(
            CycleOutcome.Approved,
            [
                Call(Role.MarketAnalyst, TeamAnswers.MarketReport),
                Call(Role.SentimentAnalyst, "This is no report.", RoleValidation.Rejected),
                Call(Role.SentimentAnalyst, "Neither is this.", RoleValidation.Rejected, attempt: 2),
                Call(Role.Strategist, TeamAnswers.Plan()),
                Call(Role.RiskManager, TeamAnswers.Review()),
            ],
            [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong))]);
        var goesOn = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(withoutSentiment), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Failed ST:Done RM:Done RG:Done EX:Skipped", StatesOf(goesOn));
        Assert.Equal("No valid answer. The cycle goes on without sentiment.", goesOn.Stations[1].Says);

        // A report that rests on no live data says so, whatever its model says of itself.
        var noLiveData = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Record(CycleOutcome.Hold, [Call(Role.SentimentAnalyst, TeamAnswers.Sentiment), Call(Role.Strategist, TeamAnswers.Hold)])),
            PageTimes.Utc);

        Assert.Equal("No live sentiment. Mixed headlines, with no clear lead.", noLiveData.Stations[1].Says);

        // The Market Analyst gives none: the Strategist is not asked, and neither is anything
        // after it. The Strategist says why, and no ticket is written.
        var withoutMarket = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Record(
                CycleOutcome.NoDecision,
                [
                    Call(Role.MarketAnalyst, "This is no report.", RoleValidation.Rejected),
                    Call(Role.MarketAnalyst, "Neither is this.", RoleValidation.Rejected, attempt: 2),
                    Call(Role.SentimentAnalyst, TeamAnswers.Sentiment),
                ])),
            PageTimes.Utc);

        Assert.Equal("MA:Failed SA:Done ST:Skipped RM:Idle RG:Skipped EX:Skipped", StatesOf(withoutMarket));
        Assert.Equal(
            ["No valid answer.", "No plan this cycle: a required report is missing.", string.Empty, "Not needed this cycle.", "No orders this cycle."],
            withoutMarket.Stations.Where(station => station.Code != "SA").Select(station => station.Says));
        Assert.Equal(AtRest, withoutMarket.Wires);
        Assert.Null(withoutMarket.Ticket);

        // The Strategist itself gives no valid plan: it says so, as a role that failed.
        var withoutPlan = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Record(
                CycleOutcome.NoDecision,
                [
                    Call(Role.MarketAnalyst, TeamAnswers.MarketReport),
                    Call(Role.SentimentAnalyst, TeamAnswers.Sentiment),
                    Call(Role.Strategist, "This is no plan.", RoleValidation.Rejected),
                    Call(Role.Strategist, "Neither is this.", RoleValidation.Rejected, attempt: 2),
                ])),
            PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Failed RM:Idle RG:Skipped EX:Skipped", StatesOf(withoutPlan));
        Assert.Equal("No valid answer.", withoutPlan.Stations[2].Says);

        // Something passed the wires to the Strategist, and nothing went on from it.
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:idle RM-RG:idle RG-EX:idle", withoutPlan.Wires);
    }

    [Fact]
    public void A_plan_that_opens_no_position_is_not_reviewed_and_one_that_holds_writes_no_ticket()
    {
        CycleCall[] analysts = [new(Role.MarketAnalyst, TeamAnswers.MarketReport), new(Role.SentimentAnalyst, TeamAnswers.Sentiment)];

        // A plan to hold: nobody after the Strategist has anything to do, and each says so.
        var hold = DeskBuilder.Of(
            Team, OnSpot, DeskBuilder.Of(Record(CycleOutcome.Hold, [.. analysts.Select(Call), Call(Role.Strategist, TeamAnswers.Hold)])), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Skipped RG:Skipped EX:Skipped", StatesOf(hold));
        Assert.Equal(
            ["Not needed this cycle.", "Not needed this cycle.", "No orders this cycle."], hold.Stations.Skip(3).Select(station => station.Says));
        Assert.Null(hold.Ticket);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:idle RM-RG:idle RG-EX:idle", hold.Wires);

        // A plan to close the position reduces risk, so the Risk Manager is not asked, which
        // it says as soon as the plan is there. The ticket says what the order is placed at.
        var closing = CycleFindings.Of(Record(
            CycleOutcome.Unreviewed,
            [.. analysts.Select(Call), Call(Role.Strategist, TeamAnswers.Close)],
            [Check(1, PlanAction.Close, GuardCheck.Of(GuardCases.Close))]));
        RoleProgress[] three = [Done(Role.MarketAnalyst), Done(Role.SentimentAnalyst), Done(Role.Strategist)];

        var planned = DeskBuilder.Of(
            Team, OnSpot, DeskBuilder.Of(Running(UpTo(CycleStep.Strategist), closing with { Checks = [], GoesOn = null }, three)), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Skipped RG:Idle EX:Idle", StatesOf(planned));
        Assert.Equal("Not required: this action reduces risk.", planned.Stations[3].Says);
        Assert.Equal(("ST", "CLOSE", "BTCUSDT 1H 09:00", null, false), Placed(planned.Ticket));
        Assert.Equal([new DeskCell("AT", "MARKET")], planned.Ticket!.Cells);

        // The Risk Guard holds it to the few rules of a plan that reduces risk, and has no order to size.
        CycleStep[] steps = [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.RiskGuard];
        var checkedClose = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running(steps, closing, three)), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Skipped RG:Done EX:Idle", StatesOf(checkedClose));
        Assert.Equal("Passed. Nothing to size.", checkedClose.Stations[4].Says);
        Assert.Equal(
            GuardCheck.Of(GuardCases.Close).Rules.Select(rule => rule.Outcome switch { RuleOutcome.Passed => true, RuleOutcome.Failed => false, _ => (bool?)null }),
            checkedClose.Rules.Select(rule => rule.Passed));
        Assert.True(checkedClose.Rules.Count(rule => rule.Passed is null) > checkedClose.Rules.Count(rule => rule.Passed == true));
        Assert.Equal(("RG", "CLOSE", "BTCUSDT 1H 09:00", "Cleared", false), Placed(checkedClose.Ticket));
        Assert.Equal([new DeskCell("AT", "MARKET")], checkedClose.Ticket!.Cells);

        // The plan went on to the Risk Guard past the station of the Risk Manager, which was not asked.
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:idle", checkedClose.Wires);

        // A plan to move the stop-loss says the price that it moves it to, and nothing of an entry.
        var adjusting = CycleFindings.Of(Record(
            CycleOutcome.Unreviewed,
            [.. analysts.Select(Call), Call(Role.Strategist, TeamAnswers.Adjust)],
            [Check(1, PlanAction.AdjustProtection, GuardCheck.Of(GuardCases.Adjust))]));
        var moved = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running(steps, adjusting, three)), PageTimes.Utc);

        Assert.Equal(("RG", "MOVE STOP", "BTCUSDT 1H 09:00", "Cleared", false), Placed(moved.Ticket));
        Assert.Equal([new DeskCell("SL", "60500")], moved.Ticket!.Cells);
    }

    [Fact]
    public void A_plan_that_the_Risk_Manager_reduces_goes_on_with_less_risk_and_one_that_it_vetoes_stays_at_its_station_and_is_dropped()
    {
        CycleCall[] three =
        [
            new(Role.MarketAnalyst, TeamAnswers.MarketReport), new(Role.SentimentAnalyst, TeamAnswers.Sentiment), new(Role.Strategist, TeamAnswers.Plan()),
        ];
        RoleProgress[] done = [.. Enum.GetValues<Role>().Select(Done)];
        CycleStep[] reviewed = [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.RiskManager];

        // Reduced to half of what was planned: the Risk Manager says to what, the ticket
        // carries the fraction that goes on, and its stamp says the same. A fraction is a
        // small share of the equity, and is written with every place that it has.
        var reduced = CycleFindings.Of(Record(
            CycleOutcome.Reduced, [.. three.Select(Call), Call(Role.RiskManager, TeamAnswers.Review("reduce", 0.005m, "Half, into resistance."))]));
        var smaller = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running(reviewed, reduced, done)), PageTimes.Utc);

        Assert.Equal("Reduced to 0.005. Half, into resistance.", smaller.Stations[3].Says);
        Assert.Equal(("RM", "OPEN LONG", "BTCUSDT 1H 09:00", "Reduced ×0.005", false), Placed(smaller.Ticket));
        Assert.Equal(Tone.Info, smaller.Ticket!.StampTone);
        Assert.Equal(
            [new("ENT", "MARKET"), new("SL", "59000"), new("TP", "64000"), new DeskCell("RISK", "×0.005")], smaller.Ticket.Cells);

        // Vetoed: the Risk Manager says so with its reasons, and stamps the ticket, which is
        // refused from then on.
        var vetoed = CycleFindings.Of(Record(
            CycleOutcome.Vetoed, [.. three.Select(Call), Call(Role.RiskManager, TeamAnswers.Review("veto", rationale: "The stop is inside the range."))]));
        var refused = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running(reviewed, vetoed, done)), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Idle EX:Idle", StatesOf(refused));
        Assert.Equal("Vetoed. The stop is inside the range.", refused.Stations[3].Says);
        Assert.Equal(("RM", "OPEN LONG", "BTCUSDT 1H 09:00", "Vetoed", true), Placed(refused.Ticket));
        Assert.Equal(Tone.Bad, refused.Ticket!.StampTone);

        // While the cycle is recorded the ticket stays where it was refused: it never went
        // on to the Risk Guard or to the exchange, which both say that they had nothing to do.
        var recording = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running([.. reviewed, CycleStep.Recording], vetoed, done)), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Skipped EX:Skipped", StatesOf(recording));
        Assert.Equal(("Not needed this cycle.", "No orders this cycle."), (recording.Stations[4].Says, recording.Stations[5].Says));
        Assert.Equal(("RM", "OPEN LONG", "BTCUSDT 1H 09:00", "Vetoed", true), Placed(recording.Ticket));
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:idle RG-EX:idle", recording.Wires);

        // And when the cycle has ended it leaves the desk as a ticket that was refused.
        var ended = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Running([.. reviewed, CycleStep.Recording], vetoed, done, CycleOutcome.Vetoed, endedAt: Close.AddSeconds(40))),
            PageTimes.Utc);

        Assert.Equal((string.Empty, "OPEN LONG", "BTCUSDT 1H 09:00", "Vetoed", true), Placed(ended.Ticket));
        Assert.Equal(recording.Stations, ended.Stations);
    }

    [Fact]
    public void A_plan_that_the_Risk_Guard_rejects_says_the_rule_that_did_not_hold_and_never_reaches_the_exchange()
    {
        // A global halt is on: the one rule that does not hold for this plan.
        var rejected = GuardCheck.Of(GuardCases.OpenLong with { GlobalHalt = true });
        var found = CycleFindings.Of(Record(
            CycleOutcome.Approved, [.. Enum.GetValues<Role>().Select(role => Call(role, TeamAnswers.Of(role)))], [Check(1, PlanAction.OpenLong, rejected)]));
        RoleProgress[] done = [.. Enum.GetValues<Role>().Select(Done)];

        var desk = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running([.. UpTo(CycleStep.RiskGuard), CycleStep.Recording], found, done)), PageTimes.Utc);

        Assert.Equal(GuardVerdict.Rejected, rejected.Verdict);
        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Failed EX:Skipped", StatesOf(desk));
        Assert.Equal(("Rejected: Global halt.", "No orders this cycle."), (desk.Stations[4].Says, desk.Stations[5].Says));

        // Each rule has its mark: the one that did not hold among those that held, and those
        // that are not asked of this plan. A mark says what the page of the risk checks says
        // of its rule, with what was measured.
        Assert.Equal(
            rejected.Rules.Select(rule => (
                rule.Outcome switch { RuleOutcome.Passed => true, RuleOutcome.Failed => false, _ => (bool?)null },
                RiskCheckPages.Says(rule, PlanAction.OpenLong, CycleKind.Scheduled))),
            desk.Rules.Select(rule => (rule.Passed, rule.Says)));
        Assert.Equal(GuardRule.NoGlobalHalt, rejected.Rules[desk.Rules.ToList().FindIndex(rule => rule.Passed == false)].Rule);
        Assert.Single(desk.Rules, rule => rule.Passed == false);
        Assert.Equal(["rule ok", "rule no", "rule"], new[] { true, false, (bool?)null }.Select(passed => Desks.ClassOf(new DeskRule(passed, "Says"))));

        // The ticket is stamped as rejected, has no size, stays with the Risk Guard, and is refused.
        Assert.Equal(("RG", "OPEN LONG", "BTCUSDT 1H 09:00", "Rejected", true), Placed(desk.Ticket));
        Assert.Equal(Tone.Bad, desk.Ticket!.StampTone);
        Assert.DoesNotContain(desk.Ticket.Cells, cell => cell.Label is "QTY" or "LEV");

        // Something passed the wire to the Risk Guard, and nothing the one to the exchange.
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:idle", desk.Wires);
    }

    [Fact]
    public void An_entry_that_was_not_placed_says_why_at_the_exchange_and_a_test_cycle_sends_nothing()
    {
        var calls = Enum.GetValues<Role>().Select(role => Call(role, TeamAnswers.Of(role))).ToList();
        var accepted = GuardCheck.Of(GuardCases.OpenLong);
        RoleProgress[] done = [.. Enum.GetValues<Role>().Select(Done)];

        // The Risk Guard accepted the plan, and no entry was placed for it: the exchange says
        // why, as the timeline of the cycle does, and the ticket is stamped as not sent.
        var notPlaced = CycleFindings.Of(Record(CycleOutcome.Approved, calls, [Check(1, PlanAction.OpenLong, accepted)], noEntry: NoEntryReason.Holding));
        var unsent = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(Running(UpTo(CycleStep.Recording), notPlaced, done)), PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Failed", StatesOf(unsent));
        Assert.Equal(CyclePages.Explain(NoEntryReason.Holding), unsent.Stations[5].Says);
        Assert.Equal(("EX", "OPEN LONG", "BTCUSDT 1H 09:00", "Not sent", false), Placed(unsent.Ticket));
        Assert.Equal(Tone.Bad, unsent.Ticket!.StampTone);

        // A test cycle comes to no step of orders (FR-CYC-12): the exchange says that it sends
        // none, the ticket is stamped as a test, and the marks of its rules say what the page
        // of the risk checks says of a check of a test cycle.
        var tested = Record(CycleOutcome.Approved, calls, [Check(1, PlanAction.OpenLong, accepted, CycleKind.Test)], kind: CycleKind.Test);
        var found = CycleFindings.Of(tested);
        var test = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Running([.. UpTo(CycleStep.RiskGuard), CycleStep.Recording], found, done, kind: CycleKind.Test)),
            PageTimes.Utc);

        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Skipped", StatesOf(test));
        Assert.Equal(($"All {Rules} rules passed. Size 0.01 BTC.", "A test cycle sends no order."), (test.Stations[4].Says, test.Stations[5].Says));
        Assert.Equal(("EX", "OPEN LONG", "BTCUSDT 1H 09:00", "Test only", false), Placed(test.Ticket));
        Assert.Equal(Tone.Info, test.Ticket!.StampTone);
        Assert.Equal(
            accepted.Rules.Select(rule => RiskCheckPages.Says(rule, PlanAction.OpenLong, CycleKind.Test)), test.Rules.Select(rule => rule.Says));

        // Its record says the same, and has no ticket.
        var recorded = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(tested), PageTimes.Utc);

        Assert.Equal(test.Stations, recorded.Stations);
        Assert.Equal(test.Rules, recorded.Rules);
        Assert.Null(recorded.Ticket);
    }

    [Fact]
    public void The_desk_of_a_record_says_what_became_of_its_orders_and_has_no_ticket()
    {
        // A plan to enter at a price, whose entry was executed and whose stop-loss rests.
        var record = Record(
            CycleOutcome.Approved,
            [
                Call(Role.MarketAnalyst, TeamAnswers.MarketReport),
                Call(Role.SentimentAnalyst, TeamAnswers.Sentiment),
                Call(Role.Strategist, TeamAnswers.Plan(entryType: "limit", entryPrice: 59900m)),
                Call(Role.RiskManager, TeamAnswers.Review()),
            ],
            [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong))],
            [Order(OrderPurpose.Entry, OrderStatus.Filled), Order(OrderPurpose.StopLoss, OrderStatus.Open)]);

        var desk = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(record), PageTimes.Utc);

        // Each order in a line of the exchange: what it is for, and what has become of it.
        Assert.Equal("MA:Done SA:Done ST:Done RM:Done RG:Done EX:Done", StatesOf(desk));
        Assert.Equal("Entry order: Executed.\nStop-loss order: Rests on the exchange.", desk.Stations[5].Says);
        Assert.Equal($"All {Rules} rules passed. Size 0.01 BTC.", desk.Stations[4].Says);
        Assert.Equal("MA-ST:on SA-ST:on ST-RM:on RM-RG:on RG-EX:on", desk.Wires);

        // The ticket of a cycle that was recorded has left the desk.
        Assert.Null(desk.Ticket);
        Assert.Equal("No ticket on the desk", desk.Dock);

        // While it ran, its ticket named the price of its entry.
        var running = DeskBuilder.Of(
            Team, OnSpot, DeskBuilder.Of(Running(UpTo(CycleStep.Orders), CycleFindings.Of(record), [.. Enum.GetValues<Role>().Select(Done)])), PageTimes.Utc);

        Assert.Equal(new DeskCell("ENT", "59900"), running.Ticket!.Cells[0]);

        // A ticket names the candle of its cycle as the page writes the time of a candle of
        // that timeframe, in the time zone of the page (NFR-USA-3).
        string TagOf(DeskAgent agent, PageTimes times) =>
            DeskBuilder.Of(Team, agent, DeskBuilder.Of(Running(UpTo(CycleStep.Orders), CycleFindings.Of(record), [.. Enum.GetValues<Role>().Select(Done)])), times).Ticket!.Tag;

        Assert.Equal("BTCUSDT 4H 24 Nov 09:00", TagOf(OnSpot with { Timeframe = Timeframe.FourHours }, PageTimes.Utc));
        Assert.Equal("BTCUSDT 1D 24 Nov", TagOf(OnSpot with { Timeframe = Timeframe.OneDay }, PageTimes.Utc));
        Assert.Equal("BTCUSDT 1H 14:30", TagOf(OnSpot, PageTimes.In("Asia/Kolkata")));
    }

    /// <summary>
    /// The cycles of the test below, each as its record: how it ended, what its roles answered,
    /// what the Risk Guard made of it, whether it came to the step of the orders, and what it placed.
    /// </summary>
    public static TheoryData<string> Cycles =>
    [
        "approved, with orders",
        "reduced, with orders",
        "vetoed",
        "a hold",
        "a close, with its order",
        "rejected by the Risk Guard",
        "no valid plan",
        "no market report",
        "no sentiment report",
        "an entry that was not placed",
        "a test cycle",
    ];

    [Theory]
    [MemberData(nameof(Cycles))]
    public void The_desk_of_a_cycle_that_ended_is_the_desk_of_its_record_in_its_stations_its_wires_and_its_rules(string what)
    {
        CycleCall market = new(Role.MarketAnalyst, TeamAnswers.MarketReport);
        CycleCall sentiment = new(Role.SentimentAnalyst, TeamAnswers.Sentiment);
        CycleCall plan = new(Role.Strategist, TeamAnswers.Plan());
        CycleCall approve = new(Role.RiskManager, TeamAnswers.Review());
        CycleCall none = new(Role.Strategist, "This is no answer.", RoleValidation.Rejected);
        var accepted = Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong));

        // The record of the cycle, and whether the cycle came to the step of the orders.
        var (record, ordered) = what switch
        {
            "approved, with orders" => (
                Record(
                    CycleOutcome.Approved,
                    [Call(market), Call(sentiment), Call(plan), Call(approve)],
                    [accepted],
                    [Order(OrderPurpose.Entry, OrderStatus.Filled), Order(OrderPurpose.StopLoss, OrderStatus.Open)]),
                true),
            "reduced, with orders" => (
                Record(
                    CycleOutcome.Reduced,
                    [Call(market), Call(sentiment), Call(plan), Call(Role.RiskManager, TeamAnswers.Review("reduce", 0.005m))],
                    [accepted],
                    [Order(OrderPurpose.Entry, OrderStatus.Filled)]),
                true),
            "vetoed" => (Record(CycleOutcome.Vetoed, [Call(market), Call(sentiment), Call(plan), Call(Role.RiskManager, TeamAnswers.Review("veto"))]), false),
            "a hold" => (Record(CycleOutcome.Hold, [Call(market), Call(sentiment), Call(Role.Strategist, TeamAnswers.Hold)]), false),
            "a close, with its order" => (
                Record(
                    CycleOutcome.Unreviewed,
                    [Call(market), Call(sentiment), Call(Role.Strategist, TeamAnswers.Close)],
                    [Check(1, PlanAction.Close, GuardCheck.Of(GuardCases.Close))],
                    [Order(OrderPurpose.Close, OrderStatus.Filled)]),
                true),
            "rejected by the Risk Guard" => (
                Record(
                    CycleOutcome.Approved,
                    [Call(market), Call(sentiment), Call(plan), Call(approve)],
                    [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong with { GlobalHalt = true }))]),
                false),
            "no valid plan" => (Record(CycleOutcome.NoDecision, [Call(market), Call(sentiment), Call(none), Call(none with { Attempt = 2 })]), false),
            "no market report" => (
                Record(
                    CycleOutcome.NoDecision,
                    [Call(none with { Role = Role.MarketAnalyst }), Call(none with { Role = Role.MarketAnalyst, Attempt = 2 }), Call(sentiment)]),
                false),
            "no sentiment report" => (
                Record(
                    CycleOutcome.Approved,
                    [
                        Call(market), Call(none with { Role = Role.SentimentAnalyst }), Call(none with { Role = Role.SentimentAnalyst, Attempt = 2 }),
                        Call(plan), Call(approve),
                    ],
                    [accepted],
                    [Order(OrderPurpose.Entry, OrderStatus.Filled)]),
                true),
            "an entry that was not placed" => (
                Record(CycleOutcome.Approved, [Call(market), Call(sentiment), Call(plan), Call(approve)], [accepted], noEntry: NoEntryReason.Margin), true),
            _ => (
                Record(
                    CycleOutcome.Approved,
                    [Call(market), Call(sentiment), Call(plan), Call(approve)],
                    [Check(1, PlanAction.OpenLong, GuardCheck.Of(GuardCases.OpenLong), CycleKind.Test)],
                    kind: CycleKind.Test),
                false),
        };

        // The cycle as it said itself when it ended: the same findings, each role as it
        // ended, and the steps that it came to.
        RoleProgress[] roles =
        [
            .. Enum.GetValues<Role>().Select(role => new RoleProgress(
                role,
                record.Calls.Any(call => call.Role == role && call.Validation == RoleValidation.Valid) ? RoleState.Done
                    : record.Calls.Any(call => call.Role == role) ? RoleState.Failed
                    : RoleState.Waiting)),
        ];
        List<CycleStep> steps = [CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts];

        steps.AddRange(Enum.GetValues<Role>().Skip(2).Where(role => record.Calls.Any(call => call.Role == role)).Select(role => role == Role.Strategist ? CycleStep.Strategist : CycleStep.RiskManager));

        if (record.Checks.Count > 0)
        {
            steps.Add(CycleStep.RiskGuard);
        }

        if (ordered)
        {
            steps.Add(CycleStep.Orders);
        }

        steps.Add(CycleStep.Recording);

        var ended = DeskBuilder.Of(
            Team,
            OnSpot,
            DeskBuilder.Of(Running(steps, CycleFindings.Of(record), roles, record.Outcome, record.Kind, endedAt: Close.AddSeconds(40))),
            PageTimes.Utc);
        var recorded = DeskBuilder.Of(Team, OnSpot, DeskBuilder.Of(record), PageTimes.Utc);

        // The same stations in the same states, saying the same. The orders of a cycle are
        // known when its record is read: until then the exchange says that they were sent.
        Assert.Equal(StatesOf(recorded), StatesOf(ended));
        Assert.Equal(recorded.Stations.Take(5), ended.Stations.Take(5));
        Assert.Equal(record.Orders.Count > 0 ? "Done." : recorded.Stations[5].Says, ended.Stations[5].Says);

        // The same wires, and the same marks of the rules.
        Assert.Equal(recorded.Wires, ended.Wires);
        Assert.Equal(recorded.Rules, ended.Rules);

        // The record has no ticket. The cycle that ended has its ticket leave, where its plan wrote one.
        Assert.Null(recorded.Ticket);
        Assert.Equal(what is "a hold" or "no valid plan" or "no market report", ended.Ticket is null);
        Assert.Equal(string.Empty, ended.Ticket?.At ?? string.Empty);
    }

    [Fact]
    public void A_page_hands_over_the_team_of_an_agent_and_its_desk_at_rest_with_how_its_last_cycle_ended()
    {
        var model = Guid.CreateVersion7();
        var agent = new AgentView(
            Guid.CreateVersion7(),
            "Swing",
            TradingMode.Demo,
            Market.Spot,
            "ETHUSDT",
            "USDT",
            Timeframe.OneHour,
            AllocatedCapital: 1000m,
            TeamAnswers.Limits,
            AgentState.Paused,
            AgentStateCause.UserPaused,
            Close,
            Close.AddDays(-1),
            StructureCanChange: false,
            HasOpenPosition: false,
            [
                new AgentRoleView(Role.MarketAnalyst, model, new AiProviderCode("claude"), "claude-test-model", "Claude Test"),
                new AgentRoleView(Role.Strategist, model, new AiProviderCode("gemini"), "gemini-test-model", DisplayName: null),
            ],
            ReassignsRoles: false,
            RolesReassignedAt: null);

        var record = Record(CycleOutcome.Hold, [Call(Role.MarketAnalyst, TeamAnswers.MarketReport), Call(Role.Strategist, TeamAnswers.Hold)]);
        var (team, desk) = DeskBuilder.For(agent, record, PageTimes.Utc);

        // Each role with its model, by the name that the catalog has for it, and with the code
        // of its provider in letters: a desk travels with its page to the connection of the
        // page, as text. A role that was given no model has none.
        Assert.Equal(
            [
                new LiveRole(Role.MarketAnalyst, "Claude Test (claude-test-model)", "claude", "Claude Test (claude-test-model)"),
                new LiveRole(Role.SentimentAnalyst, null),
                new LiveRole(Role.Strategist, "gemini-test-model", "gemini", "gemini-test-model"),
                new LiveRole(Role.RiskManager, null),
            ],
            team);

        // The agent of the desk: what it trades, and that a paused agent runs no cycle.
        Assert.Equal(new DeskAgent("ETHUSDT", "ETH", Market.Spot, TradingMode.Demo, Timeframe.OneHour, Runs: false), desk.Agent);

        // The desk at rest is the desk of the record, and the line beside its heading is
        // handed how that cycle ended and the state of the agent, in the words of the pages.
        var rest = DeskBuilder.Of(team, desk.Agent, DeskBuilder.Of(record), PageTimes.Utc);

        Assert.Equal(rest.Stations, desk.Rest.Stations);
        Assert.Equal((rest.Wires, rest.Dock), (desk.Rest.Wires, desk.Rest.Dock));
        Assert.Equal((CyclePages.Describe(CycleOutcome.Hold), "Paused", null), (desk.LastOutcome, desk.State, desk.Heading));

        // An agent that has run no cycle has a desk with none on it, and no outcome to say.
        var (_, fresh) = DeskBuilder.For(agent with { State = AgentState.Running }, last: null, PageTimes.Utc);

        Assert.Equal((null, "Running", true), (fresh.LastOutcome, fresh.State, fresh.Agent.Runs));
        Assert.Equal("Waiting for the next candle close.", fresh.Rest.Stations[0].Says);
    }

    /// <summary>What the stations of a desk do, in the order of the desk: <c>MA:Done SA:Working</c>.</summary>
    private static string StatesOf(DeskView desk) => string.Join(' ', desk.Stations.Select(station => $"{station.Code}:{station.State}"));

    /// <summary>Where a ticket lies, what it is headed with, what it is for, its stamp, and whether it is refused.</summary>
    private static (string? At, string? Action, string? Tag, string? Stamp, bool Refused) Placed(DeskTicket? ticket) =>
        (ticket?.At, ticket?.Action, ticket?.Tag, ticket?.Stamp, ticket?.Refused ?? false);

    /// <summary>Every step of a cycle up to one, in their order: a cycle that leaves none out.</summary>
    private static IReadOnlyList<CycleStep> UpTo(CycleStep step) => [.. Enum.GetValues<CycleStep>().Where(reached => reached <= step)];

    private static RoleProgress Doing(Role role) => new(role, RoleState.Working);

    private static RoleProgress Done(Role role) => new(role, RoleState.Done, Attempts: 1, RoleCallOutcome.Succeeded, RoleValidation.Valid);

    /// <summary>
    /// A cycle as <see cref="ICycleProgress"/> says it: at the last of the steps that it came
    /// to, with what the roles that the test names do, and every other role waiting.
    /// </summary>
    private static RunningCycle Running(
        IReadOnlyList<CycleStep> steps,
        CycleFindings found,
        IReadOnlyList<RoleProgress> roles,
        CycleOutcome? outcome = null,
        CycleKind kind = CycleKind.Scheduled,
        DateTimeOffset? endedAt = null) =>
        new(
            CycleId,
            kind,
            Close,
            Close.AddSeconds(2),
            [.. steps.Select((step, index) => new ReachedStep(step, Close.AddSeconds(2 + index)))],
            [.. Enum.GetValues<Role>().Select(role => roles.FirstOrDefault(given => given.Role == role) ?? new RoleProgress(role, RoleState.Waiting))],
            endedAt,
            found,
            outcome);

    private static readonly Guid CycleId = Guid.CreateVersion7();

    /// <summary>The record of a cycle, as its user reads it, with the calls, the checks, and the orders that the test names.</summary>
    private static CycleRecord Record(
        CycleOutcome outcome,
        IReadOnlyList<RoleCallView> calls,
        IReadOnlyList<RiskCheckView>? checks = null,
        IReadOnlyList<CycleOrderView>? orders = null,
        NoEntryReason? noEntry = null,
        CycleKind kind = CycleKind.Scheduled) =>
        new(CycleId, Close, TradingMode.Demo, Close.AddSeconds(2), Close.AddSeconds(40), outcome, DataPackage: null, calls, checks ?? [], orders ?? [], noEntry, kind);

    /// <summary>A call of a role that a test names: the role, what its model answered, and what the validation made of it.</summary>
    private sealed record CycleCall(Role Role, string Answered, RoleValidation Validation = RoleValidation.Valid, int Attempt = 1);

    private static RoleCallView Call(CycleCall call) => Call(call.Role, call.Answered, call.Validation, call.Attempt);

    /// <summary>A call of a role as its user reads it: unless the test says otherwise, one whose answer was valid.</summary>
    private static RoleCallView Call(
        Role role, string answered, RoleValidation validation = RoleValidation.Valid, int attempt = 1, int? liveSearches = null) =>
        new(
            role,
            attempt,
            "Claude",
            StoredAgentRows.TeamModel,
            ModelName: null,
            Templates: [],
            Close.AddSeconds(3 + attempt),
            LatencyMs: 1500,
            InputTokens: 1200,
            OutputTokens: 150,
            liveSearches,
            RoleCallOutcome.Succeeded,
            validation,
            Rejection: validation == RoleValidation.Rejected ? "rationale: Missing" : null,
            answered);

    /// <summary>A check of the Risk Guard as its user reads it, with what the check made of its plan.</summary>
    private static RiskCheckView Check(int sequence, PlanAction action, GuardResult result, CycleKind kind = CycleKind.Scheduled) =>
        new(
            CycleId,
            Close,
            TradingMode.Demo,
            sequence,
            action,
            Close.AddSeconds(39),
            result.Verdict,
            result.Size?.Quantity,
            result.Size?.Leverage,
            result.Rules,
            kind,
            result.EntryPrice);

    /// <summary>An order of a cycle as its user reads it: what it is for, and what has become of it.</summary>
    private static CycleOrderView Order(OrderPurpose purpose, OrderStatus status) =>
        new(
            purpose,
            purpose == OrderPurpose.StopLoss ? OrderType.Stop : OrderType.Market,
            purpose == OrderPurpose.Entry ? OrderSide.Buy : OrderSide.Sell,
            "BTCUSDT",
            Price: purpose == OrderPurpose.StopLoss ? 59_000m : null,
            StopLoss: null,
            TakeProfit: null,
            Quantity: 0.01m,
            status,
            ExecutedQuantity: status == OrderStatus.Filled ? 0.01m : 0m,
            AveragePrice: status == OrderStatus.Filled ? 60_000m : null,
            ClientOrderId: Guid.CreateVersion7().ToString("N"),
            ExchangeOrderId: "7001",
            Close.AddSeconds(39),
            Close.AddSeconds(40));
}
