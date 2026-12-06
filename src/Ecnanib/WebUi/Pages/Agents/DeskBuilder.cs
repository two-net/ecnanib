using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.WebUi.Layout;
using Ecnanib.WebUi.Live;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>What the desk needs to know of the agent whose team it shows.</summary>
/// <param name="Symbol">The symbol that the agent trades.</param>
/// <param name="Base">The asset that is bought and sold.</param>
/// <param name="Market">The market.</param>
/// <param name="Mode">The mode.</param>
/// <param name="Timeframe">The timeframe.</param>
/// <param name="Runs">Whether the agent runs cycles now.</param>
public sealed record DeskAgent(string Symbol, string Base, Market Market, TradingMode Mode, Timeframe Timeframe, bool Runs);

/// <summary>A cycle as the desk shows it: one that runs, or the last one that was recorded.</summary>
/// <param name="Id">What tells it from another.</param>
/// <param name="Kind">What started it.</param>
/// <param name="ClosedAt">When its candle closed.</param>
/// <param name="At">The step that it is at, or null for a cycle that has ended.</param>
/// <param name="Roles">What each role does, or did.</param>
/// <param name="Findings">What the team found so far.</param>
/// <param name="Outcome">How it ended, or null while that is not decided.</param>
/// <param name="Orders">The orders that it placed, each in a line, or null where they are not known yet.</param>
/// <param name="Recorded">Whether it is read from its record: the ticket of such a cycle has left the desk.</param>
public sealed record DeskCycle(
    string Id,
    CycleKind Kind,
    DateTimeOffset ClosedAt,
    CycleStep? At,
    IReadOnlyList<RoleProgress> Roles,
    CycleFindings Findings,
    CycleOutcome? Outcome,
    IReadOnlyList<string>? Orders,
    bool Recorded);

/// <summary>
/// Makes the desk of an agent's team from what a cycle says of itself (FR-ANI-1): what each
/// station does and says, which wires something has passed, the marks of the rules of the Risk
/// Guard, and the ticket with where it lies. The desk of a cycle that runs is made from what
/// the cycle says as it goes (<see cref="ICycleProgress"/>), and the desk at rest from the
/// record of the last cycle: both say the same things of a cycle, so the desk does not change
/// when a cycle that ended becomes its record. See docs/agent-screen.md.
/// </summary>
/// <remarks>
/// Nothing here decides anything: every word of a station is what its role answered, as it was
/// validated, or a fixed sentence of <see cref="DeskPages"/>. What a model answered is written
/// as text, and is nothing that the page acts on.
/// </remarks>
public static class DeskBuilder
{
    /// <summary>A cycle that runs, or ended a moment ago, as the desk shows it.</summary>
    public static DeskCycle Of(RunningCycle running)
    {
        ArgumentNullException.ThrowIfNull(running);

        return new DeskCycle(
            running.CycleId.ToString(),
            running.Kind,
            running.ClosedAt,
            running.EndedAt is null && running.Steps.Count > 0 ? running.Steps[^1].Step : null,
            running.Roles,
            running.Findings ?? Nothing,
            running.Outcome,

            // What a cycle placed is known when its record is read. One that did not come to
            // the step of the orders placed none, which is known already.
            Orders: running.Steps.Any(reached => reached.Step == CycleStep.Orders) ? null : [],
            Recorded: false);
    }

    /// <summary>A cycle that was recorded, as the desk shows it at rest.</summary>
    public static DeskCycle Of(CycleRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        var findings = CycleFindings.Of(record);

        // A role that has a result is done. One that was called and has none failed. One that
        // was not called was not needed.
        RoleProgress Of(Role role, bool found) => new(
            role,
            found ? RoleState.Done : record.Calls.Any(call => call.Role == role) ? RoleState.Failed : RoleState.Waiting);

        return new DeskCycle(
            record.Id.ToString(),
            record.Kind,
            record.ClosedAt,
            At: null,
            [
                Of(Role.MarketAnalyst, findings.Market is not null),
                Of(Role.SentimentAnalyst, findings.Sentiment is not null),
                Of(Role.Strategist, findings.Plan is not null),
                Of(Role.RiskManager, findings.Review is not null),
            ],
            findings,
            record.Outcome,
            [.. record.Orders.Select(order => DeskPages.Order(CyclePages.Describe(order.Purpose), CyclePages.Describe(order.Status)))],
            Recorded: true);
    }

    private static CycleFindings Nothing { get; } = new(null, null, null, null, null, [], null);

    /// <summary>
    /// The team of an agent and its desk at rest, as a page hands them to the part that shows
    /// the desk: each role with the model that it was given, by the name that the catalog has
    /// for it, and the desk with the last cycle that was recorded on it, or with none.
    /// </summary>
    /// <param name="agent">The agent.</param>
    /// <param name="last">The last cycle of the agent that was recorded, or null for an agent that has run none.</param>
    /// <param name="times">The times of the page.</param>
    public static (IReadOnlyList<LiveRole> Team, LiveDesk Desk) For(AgentView agent, CycleRecord? last, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(agent);
        ArgumentNullException.ThrowIfNull(times);

        // The desk is of the mode that the agent is in, as the exchange that it names is
        // (FR-BIN-11): the last cycle of the other mode is among the decisions, where it says
        // its mode, and is not shown here as what the team last did.
        if (last is not null && last.Mode != agent.Mode)
        {
            last = null;
        }

        // A role that was given no model says so.
        IReadOnlyList<LiveRole> team =
        [
            .. Enum.GetValues<Role>().Select(role => agent.Roles.FirstOrDefault(given => given.Role == role) is { } given
                ? new LiveRole(role, AgentPages.NameOf(given.Identifier, given.DisplayName), given.Provider.Value, AgentPages.NameOf(given.Identifier, given.DisplayName))
                : new LiveRole(role, null)),
        ];

        var of = new DeskAgent(
            agent.Symbol,
            Dashboard.DashboardPages.BaseOf(agent.Symbol, agent.QuoteAsset),
            agent.Market,
            agent.Mode,
            agent.Timeframe,
            AgentStates.RunsCycles(agent.State));

        return (
            team,
            new LiveDesk(
                of,
                Of(team, of, last is null ? null : Of(last), times),
                last is null ? null : CyclePages.Describe(last.Outcome),
                AgentPages.Describe(agent.State)));
    }

    /// <summary>The desk of a team, with a cycle on it or at rest.</summary>
    /// <param name="team">The roles of the team, each with its model.</param>
    /// <param name="agent">The agent.</param>
    /// <param name="cycle">The cycle that the desk shows, or null for an agent that has run none.</param>
    /// <param name="times">The times of the page, for the candle that a ticket names.</param>
    public static DeskView Of(IReadOnlyList<LiveRole> team, DeskAgent agent, DeskCycle? cycle, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(team);
        ArgumentNullException.ThrowIfNull(agent);
        ArgumentNullException.ThrowIfNull(times);

        var says = new Dictionary<string, (StationState State, string Says)>(StringComparer.Ordinal);

        foreach (var code in Desks.Stations)
        {
            says[code] = (StationState.Idle, string.Empty);
        }

        IReadOnlyList<DeskRule> rules = [];
        DeskTicket? ticket = null;

        if (cycle is null)
        {
            var idle = agent.Runs ? DeskPages.WaitingForClose : DeskPages.NotRunning;

            says[Desks.MarketAnalyst] = (StationState.Idle, idle);
            says[Desks.SentimentAnalyst] = (StationState.Idle, idle);
        }
        else
        {
            var found = cycle.Findings;
            var ended = cycle.At is null;
            var plan = found.Plan;

            // The analysts.
            says[Desks.MarketAnalyst] = StationOf(cycle, Role.MarketAnalyst, found.Market is { } market
                ? $"{DeskPages.Found(market.Bias, market.Volatility)} {market.Rationale}"
                : null);
            says[Desks.SentimentAnalyst] = StationOf(cycle, Role.SentimentAnalyst, found.Sentiment is { } mood
                ? $"{DeskPages.Found(mood.Read.Bias, mood.Read.Confidence, mood.LiveData)} {mood.Read.Rationale}"
                : null);

            // The Strategist, who is not asked when the report that it needs is missing: the one
            // of the Market Analyst. Nor is it asked in a cycle that ended before its turn.
            says[Desks.Strategist] = StationOf(cycle, Role.Strategist, plan?.Rationale);

            if (says[Desks.Strategist].State == StationState.Idle && (ended || Past(cycle, CycleStep.Strategist)))
            {
                says[Desks.Strategist] = (
                    StationState.Skipped,
                    says[Desks.MarketAnalyst].State == StationState.Failed ? DeskPages.NoPlan : DeskPages.NoPlanEndedFirst);
            }

            // The Risk Manager, who reviews a plan that opens a position, and no other.
            says[Desks.RiskManager] = StationOf(cycle,
                Role.RiskManager,
                found.Review is { } review ? $"{DeskPages.Reviewed(review.Verdict, review.RiskFraction)} {review.Rationale}" : null);

            if (says[Desks.RiskManager].State == StationState.Idle && plan is not null && (ended || Past(cycle, CycleStep.RiskManager) || !plan.OpensPosition))
            {
                says[Desks.RiskManager] = (StationState.Skipped, DeskPages.NoReview(plan.Action));
            }

            // The Risk Guard: its rules, and what they came to.
            if (found.Checks.Count > 0)
            {
                var last = found.Checks[^1];
                var refused = found.Checks.FirstOrDefault(check => check.Verdict == GuardVerdict.Rejected);

                rules =
                [
                    .. last.Rules.Select(rule => new DeskRule(
                        rule.Outcome switch
                        {
                            RuleOutcome.Passed => true,
                            RuleOutcome.Failed => false,
                            _ => null,
                        },
                        RiskCheckPages.Says(rule, last.Action, cycle.Kind))),
                ];

                says[Desks.RiskGuard] = refused is not null
                    ? (StationState.Failed, DeskPages.Rejected(RiskCheckPages.NameOf(
                        refused.Rules.FirstOrDefault(rule => rule.Outcome is RuleOutcome.Failed or RuleOutcome.Unknown)?.Rule ?? refused.Rules[0].Rule)))
                    : (StationState.Done, last.Quantity is { } quantity
                        ? DeskPages.Cleared(last.Rules.Count, AgentPages.Number(quantity), agent.Base, agent.Market == Market.Futures ? last.Leverage : null)
                        : DeskPages.ClearedNothingToSize);
            }
            else if (cycle.At == CycleStep.RiskGuard)
            {
                says[Desks.RiskGuard] = (StationState.Working, DeskPages.Checking);
            }
            else if (ended || Past(cycle, CycleStep.RiskGuard))
            {
                says[Desks.RiskGuard] = (StationState.Skipped, DeskPages.NotNeeded);
            }

            // The exchange.
            if (cycle.At == CycleStep.Orders)
            {
                says[Desks.Exchange] = (StationState.Working, DeskPages.Sending);
            }
            else if (ended || Past(cycle, CycleStep.Orders))
            {
                says[Desks.Exchange] = cycle switch
                {
                    { Orders: { Count: > 0 } placed } => (StationState.Done, string.Join('\n', placed)),
                    { Kind: CycleKind.Test } => (StationState.Skipped, DeskPages.TestSendsNothing),
                    { Findings.NoEntry: { } none } => (StationState.Failed, CyclePages.Explain(none)),
                    { Orders: null } when Reached(cycle, CycleStep.Orders) => (StationState.Done, DeskPages.Sent),
                    _ => (StationState.Skipped, DeskPages.NoOrders),
                };
            }

            ticket = TicketOf(agent, cycle, says, times);
        }

        return new DeskView(
            [.. Desks.Stations.Select(code => StationOf(code, team, agent, says[code]))],
            WiresOf(says),
            rules,
            ticket,
            DeskPages.TicketAt(ticket?.At ?? string.Empty));
    }

    /// <summary>What the station of a role does and says: what it found, or what it does about finding it.</summary>
    private static (StationState State, string Says) StationOf(DeskCycle cycle, Role role, string? found)
    {
        var progress = cycle.Roles.FirstOrDefault(given => given.Role == role);

        return progress switch
        {
            // Done, with what it found: a role says that as its run ends.
            { State: RoleState.Done } => (StationState.Done, found ?? string.Empty),
            { State: RoleState.Failed } => (StationState.Failed, DeskPages.NoAnswer(role)),

            // A call that gave no valid result is made once more (FR-TEAM-9).
            { State: RoleState.Working, Attempts: > 0 } => (StationState.Working, DeskPages.AskedAgain),
            { State: RoleState.Working } => (StationState.Working, DeskPages.Working(role)),
            _ => (StationState.Idle, string.Empty),
        };
    }

    /// <summary>Whether a cycle that runs has come to a step.</summary>
    private static bool Reached(DeskCycle cycle, CycleStep step) => cycle.At is null || cycle.At >= step;

    /// <summary>Whether a cycle that runs has gone beyond a step.</summary>
    private static bool Past(DeskCycle cycle, CycleStep step) => cycle.At is { } at && at > step;

    private static DeskStation StationOf(string code, IReadOnlyList<LiveRole> team, DeskAgent agent, (StationState State, string Says) says)
    {
        if (code == Desks.RiskGuard)
        {
            return new DeskStation(code, DeskPages.RiskGuard, says.State, says.Says, Note: DeskPages.FixedRules);
        }

        if (code == Desks.Exchange)
        {
            return new DeskStation(code, DeskPages.Exchange, says.State, says.Says, Note: DeskPages.ExchangeOf(agent.Market, agent.Mode));
        }

        var role = Enum.GetValues<Role>().Single(known => Desks.CodeOf(known) == code);
        var given = team.FirstOrDefault(member => member.Role == role);

        return new DeskStation(
            code, AgentPages.Describe(role).Name, says.State, says.Says, given?.Provider, given?.Name, given?.Name is null ? AgentReportPages.NoModel : null);
    }

    /// <summary>
    /// The wires, each as the script of the desk reads it: something is passing a wire while
    /// the station that it leads to works, and has passed it once that station, or one after
    /// it, has done something.
    /// </summary>
    private static string WiresOf(IReadOnlyDictionary<string, (StationState State, string Says)> says)
    {
        string[] order = [Desks.Strategist, Desks.RiskManager, Desks.RiskGuard, Desks.Exchange];

        static bool Did(StationState state) => state is StationState.Working or StationState.Done or StationState.Failed;

        string StateOf(string to)
        {
            if (says[to].State == StationState.Working)
            {
                return Desks.Flow;
            }

            return order.SkipWhile(code => code != to).Any(code => Did(says[code].State)) ? Desks.On : Desks.Idle;
        }

        return string.Join(
            ' ',
            Desks.Wire(Desks.MarketAnalyst, Desks.Strategist, StateOf(Desks.Strategist)),
            Desks.Wire(Desks.SentimentAnalyst, Desks.Strategist, StateOf(Desks.Strategist)),
            Desks.Wire(Desks.Strategist, Desks.RiskManager, StateOf(Desks.RiskManager)),
            Desks.Wire(Desks.RiskManager, Desks.RiskGuard, StateOf(Desks.RiskGuard)),
            Desks.Wire(Desks.RiskGuard, Desks.Exchange, StateOf(Desks.Exchange)));
    }

    /// <summary>
    /// The ticket of a cycle that runs: the plan of the Strategist, as it travels to the
    /// exchange. A plan that holds writes no ticket, and the ticket of a cycle that was
    /// recorded has left the desk.
    /// </summary>
    private static DeskTicket? TicketOf(
        DeskAgent agent, DeskCycle cycle, IReadOnlyDictionary<string, (StationState State, string Says)> says, PageTimes times)
    {
        if (cycle.Recorded || cycle.Findings.Plan is not { } plan || plan.Action == PlanAction.Hold)
        {
            return null;
        }

        var found = cycle.Findings;
        var review = found.Review;
        var check = found.Checks.Count > 0 ? found.Checks[^1] : null;
        var refusedByGuard = found.Checks.Any(guard => guard.Verdict == GuardVerdict.Rejected);

        // Where it lies: with the last station that took it up. A cycle that ended has it leave.
        var at = cycle.At switch
        {
            null => string.Empty,
            CycleStep.Strategist => Desks.Strategist,
            CycleStep.RiskManager => Desks.RiskManager,
            CycleStep.RiskGuard => Desks.RiskGuard,
            CycleStep.Orders => Desks.Exchange,

            // While the cycle is recorded, it lies where it came to last: at the exchange when
            // the Risk Guard let it go on, and otherwise with whoever refused it, or had it last.
            _ when refusedByGuard => Desks.RiskGuard,
            _ when check is not null => Desks.Exchange,
            _ when plan.OpensPosition => Desks.RiskManager,
            _ => Desks.Strategist,
        };

        var cells = new List<DeskCell>();

        switch (plan.Action)
        {
            case PlanAction.Close:
                cells.Add(new DeskCell(DeskPages.AtCell, DeskPages.AtMarket));
                break;

            case PlanAction.AdjustProtection:
                if (plan.StopLoss is { } moved)
                {
                    cells.Add(new DeskCell(DeskPages.StopCell, AgentPages.Number(moved)));
                }

                if (plan.TakeProfit is { } target)
                {
                    cells.Add(new DeskCell(DeskPages.TargetCell, AgentPages.Number(target)));
                }

                break;

            default:
                cells.Add(new DeskCell(DeskPages.EntryCell, plan.EntryPrice is { } entry ? AgentPages.Number(entry) : DeskPages.AtMarket));

                if (plan.StopLoss is { } stop)
                {
                    cells.Add(new DeskCell(DeskPages.StopCell, AgentPages.Number(stop)));
                }

                if (plan.TakeProfit is { } profit)
                {
                    cells.Add(new DeskCell(DeskPages.TargetCell, AgentPages.Number(profit)));
                }

                // The fraction that goes on: what the Risk Manager reduced it to, where it did.
                if ((review?.RiskFraction ?? plan.RiskFraction) is { } fraction)
                {
                    cells.Add(new DeskCell(DeskPages.RiskCell, DeskPages.Fraction(fraction)));
                }

                // What the Risk Guard sized, once it has.
                if (check is { Verdict: GuardVerdict.Accepted, Quantity: { } quantity })
                {
                    cells.Add(new DeskCell(DeskPages.QuantityCell, AgentPages.Number(quantity)));

                    if (agent.Market == Market.Futures && check.Leverage is { } leverage)
                    {
                        cells.Add(new DeskCell(DeskPages.LeverageCell, Amounts.Times(leverage)));
                    }
                }

                break;
        }

        // The stamp of the station that it passed last.
        (string Text, Tone Tone)? stamp = null;

        if (review is not null)
        {
            stamp = review.Verdict switch
            {
                ReviewVerdict.Approve => (DeskPages.Approved, Tone.Info),
                ReviewVerdict.Reduce => (DeskPages.ReducedTo(review.RiskFraction), Tone.Info),
                _ => (DeskPages.Vetoed, Tone.Bad),
            };
        }

        if (check is not null)
        {
            stamp = refusedByGuard ? (DeskPages.RejectedStamp, Tone.Bad) : (DeskPages.ClearedStamp, Tone.Good);
        }

        if (says[Desks.Exchange].State is StationState.Done or StationState.Failed or StationState.Skipped && !refusedByGuard && review?.Verdict != ReviewVerdict.Veto)
        {
            stamp = cycle.Kind == CycleKind.Test
                ? (DeskPages.TestOnlyStamp, Tone.Info)
                : found.NoEntry is not null ? (DeskPages.NotSentStamp, Tone.Bad) : (DeskPages.SentStamp, Tone.Good);
        }

        return new DeskTicket(
            cycle.Id,
            at,
            DeskPages.Action(plan.Action),
            DeskPages.Tag(agent.Symbol, agent.Timeframe, times.Short(cycle.ClosedAt, agent.Timeframe)),
            cells,
            stamp?.Text,
            stamp?.Tone ?? Tone.Info,
            Refused: refusedByGuard || (review?.Verdict == ReviewVerdict.Veto && plan.Action != PlanAction.Reverse));
    }
}
