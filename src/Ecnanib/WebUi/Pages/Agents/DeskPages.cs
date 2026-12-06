using System.Globalization;
using Ecnanib.DecisionEngine;
using Ecnanib.Shared;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>
/// The texts of the desk of an agent's team, in one place (NFR-USA-4): six stations joined by a
/// wire, and the ticket that travels between them (FR-ANI-1). What a role is called is said by
/// <see cref="AgentPages"/>, as on every screen. See docs/agent-screen.md.
/// </summary>
public static class DeskPages
{
    /// <summary>The heading of the desk on the screen of an agent.</summary>
    public static string Heading => "The desk";

    /// <summary>The name of the station of the Risk Guard, which is fixed rules and no model (FR-RSK-3).</summary>
    public static string RiskGuard => "Risk Guard";

    /// <summary>The name of the station of the exchange.</summary>
    public static string Exchange => "Exchange";

    /// <summary>What the station of the Risk Guard says in place of a model.</summary>
    public static string FixedRules => "Fixed rules, not AI";

    /// <summary>What the station of the exchange says in place of a model: the market and the mode that the orders go to (FR-BIN-11).</summary>
    public static string ExchangeOf(Market market, TradingMode mode) => $"Binance {AgentPages.NameOf(market)}, {AgentPages.NameOf(mode)}";

    /// <summary>What an empty tray says: where a ticket would lie.</summary>
    public static string Tray => "Ticket tray";

    /// <summary>What the one tray of a narrow desk says while no ticket is on the desk.</summary>
    public static string NoTicket => "No ticket on the desk";

    /// <summary>What the two analysts say while no cycle has run and the agent runs: when the team works next.</summary>
    public static string WaitingForClose => "Waiting for the next candle close.";

    /// <summary>What they say for an agent that does not run.</summary>
    public static string NotRunning => "Not running.";

    /// <summary>What a role says while its model is being called.</summary>
    public static string Working(Role role) => role switch
    {
        Role.MarketAnalyst => "Reading the market.",
        Role.SentimentAnalyst => "Reading the news and the mood.",
        Role.Strategist => "Writing a plan.",
        Role.RiskManager => "Reviewing the plan.",
        _ => throw new ArgumentOutOfRangeException(nameof(role), role, "No such role."),
    };

    /// <summary>What a role says while it is called once more, after a call that gave no valid result (FR-TEAM-9).</summary>
    public static string AskedAgain => "No valid answer. Asking once more.";

    /// <summary>What a role says that gave no valid result.</summary>
    public static string NoAnswer(Role role) => role == Role.SentimentAnalyst
        ? "No valid answer. The cycle goes on without sentiment."
        : "No valid answer.";

    /// <summary>What the Market Analyst found, before its reasons: <c>Bullish, high volatility.</c></summary>
    public static string Found(Bias bias, Volatility volatility) => $"{Describe(bias)}, {Describe(volatility)} volatility.";

    /// <summary>What the Sentiment Analyst found, before its reasons: <c>Bearish, confidence 0.62.</c>, or that it had no live data.</summary>
    public static string Found(Bias bias, decimal confidence, bool liveData) =>
        liveData ? $"{Describe(bias)}, confidence {Amounts.Number(confidence, 2)}." : "No live sentiment.";

    /// <summary>A bias, as a word.</summary>
    public static string Describe(Bias bias) => bias switch
    {
        Bias.Bullish => "Bullish",
        Bias.Bearish => "Bearish",
        _ => "Neutral",
    };

    /// <summary>How much a market moves, as a word within a sentence.</summary>
    public static string Describe(Volatility volatility) => volatility switch
    {
        Volatility.Low => "low",
        Volatility.High => "high",
        _ => "normal",
    };

    /// <summary>What the Strategist says when it was not asked: a report that it needs is missing.</summary>
    public static string NoPlan => "No plan this cycle: a required report is missing.";

    /// <summary>
    /// What the Strategist says when it was not asked although the report that it needs is
    /// there: the cycle ended before its turn, as one that a loss limit ended does.
    /// </summary>
    public static string NoPlanEndedFirst => "No plan this cycle: the cycle ended before the Strategist was asked.";

    /// <summary>What the Risk Manager says when it was not asked, for a plan that opens nothing.</summary>
    public static string NoReview(PlanAction action) => action is PlanAction.Close or PlanAction.AdjustProtection
        ? "Not required: this action reduces risk."
        : NotNeeded;

    /// <summary>What a station says that a cycle did not need.</summary>
    public static string NotNeeded => "Not needed this cycle.";

    /// <summary>What the verdict of the Risk Manager is, before its reasons: <c>Reduced to 0.50.</c></summary>
    public static string Reviewed(ReviewVerdict verdict, decimal? fraction) => verdict switch
    {
        ReviewVerdict.Approve => "Approved.",
        ReviewVerdict.Reduce when fraction is { } reduced => $"Reduced to {Written(reduced)}.",
        ReviewVerdict.Reduce => "Reduced.",
        _ => "Vetoed.",
    };

    /// <summary>What the Risk Guard says while it applies its rules.</summary>
    public static string Checking => "Checking the rules.";

    /// <summary>What it says when every rule held and it sized an order: <c>All 9 rules passed. Size 0.513 ETH at 3x.</c></summary>
    public static string Cleared(int rules, string quantity, string baseAsset, int? leverage) =>
        $"All {rules.ToString(CultureInfo.InvariantCulture)} rules passed. Size {quantity} {baseAsset}{(leverage is { } times ? $" at {Amounts.Times(times)}" : string.Empty)}.";

    /// <summary>What it says when every rule held and there was nothing to size, as for a close.</summary>
    public static string ClearedNothingToSize => "Passed. Nothing to size.";

    /// <summary>What it says when a rule did not hold: the first that did not.</summary>
    public static string Rejected(string rule) => $"Rejected: {rule}.";

    /// <summary>What the exchange says while the orders of a cycle are being placed.</summary>
    public static string Sending => "Sending.";

    /// <summary>What it says when they were, before the record of the cycle is read.</summary>
    public static string Sent => "Done.";

    /// <summary>What it says for a cycle that placed no order.</summary>
    public static string NoOrders => "No orders this cycle.";

    /// <summary>What it says for a test cycle, which places none (FR-CYC-12).</summary>
    public static string TestSendsNothing => "A test cycle sends no order.";

    /// <summary>An order of a cycle, in a line: what it is for and what became of it.</summary>
    public static string Order(string purpose, string status) => $"{purpose}: {status}.";

    /// <summary>What a ticket is headed with: what its plan does, in capitals, as a ticket is written.</summary>
    public static string Action(PlanAction action) => action switch
    {
        PlanAction.OpenLong => "OPEN LONG",
        PlanAction.OpenShort => "OPEN SHORT",
        PlanAction.Reverse => "REVERSE",
        PlanAction.Close => "CLOSE",
        PlanAction.AdjustProtection => "MOVE STOP",
        _ => "HOLD",
    };

    /// <summary>What a ticket is for: the symbol, the timeframe, and the candle of its cycle.</summary>
    public static string Tag(string symbol, Timeframe timeframe, string candle) => $"{symbol} {timeframe.Code()} {candle}";

    /// <summary>The short names of the fields of a ticket.</summary>
    public static string EntryCell => "ENT";

    public static string StopCell => "SL";

    public static string TargetCell => "TP";

    public static string RiskCell => "RISK";

    public static string QuantityCell => "QTY";

    public static string LeverageCell => "LEV";

    public static string AtCell => "AT";

    /// <summary>What the entry of a ticket says for an order at the market.</summary>
    public static string AtMarket => "MARKET";

    /// <summary>The risk fraction of a plan, as a ticket writes it: <c>×0.50</c>, <c>×0.005</c>.</summary>
    public static string Fraction(decimal fraction) => $"×{Written(fraction)}";

    /// <summary>
    /// A risk fraction with two places, or with as many as it has: a fraction is a small share
    /// of an equity, and a plan that was reduced to <c>0.005</c> is not written as <c>0.01</c>.
    /// </summary>
    private static string Written(decimal fraction) => Amounts.Number(fraction, Math.Max(2, Amounts.PlacesOf(fraction)));

    /// <summary>The stamps of a ticket.</summary>
    public static string Approved => "Approved";

    public static string ReducedTo(decimal? fraction) => fraction is { } reduced ? $"Reduced {Fraction(reduced)}" : "Reduced";

    public static string Vetoed => "Vetoed";

    public static string ClearedStamp => "Cleared";

    public static string RejectedStamp => "Rejected";

    public static string SentStamp => "Sent";

    public static string NotSentStamp => "Not sent";

    public static string TestOnlyStamp => "Test only";

    /// <summary>Where the ticket is, for the one tray of a narrow desk.</summary>
    public static string TicketAt(string station) => station switch
    {
        Desks.Strategist => "The ticket is with the Strategist",
        Desks.RiskManager => "The ticket is with the Risk Manager",
        Desks.RiskGuard => "The ticket is with the Risk Guard",
        Desks.Exchange => "The ticket is at the exchange",
        _ => NoTicket,
    };

    /// <summary>What the line beside the heading of the desk says while a cycle runs: which one, and what the team does.</summary>
    public static string Running(string candle, CycleKind kind, CycleStep step) =>
        $"Cycle of {candle}{(kind == CycleKind.Test ? " (test)" : string.Empty)}: {Doing(step)}";

    /// <summary>What the team does at a step of a cycle, within that line.</summary>
    public static string Doing(CycleStep step) => step switch
    {
        CycleStep.Settling => "orders are settled with the exchange",
        CycleStep.DataPackage => "the data package is built",
        CycleStep.Analysts => "the analysts are reading the market",
        CycleStep.Strategist => "the Strategist is writing a plan",
        CycleStep.RiskManager => "the Risk Manager is reviewing the plan",
        CycleStep.RiskGuard => "the Risk Guard is checking limits",
        CycleStep.Orders => "orders are going to the exchange",
        _ => "the cycle is being recorded",
    };

    /// <summary>What the line says while no cycle runs and the agent does: how the last one ended, and when the next candle closes.</summary>
    public static string NextClose(string? lastOutcome, string closesAt) =>
        lastOutcome is null ? $"Next candle closes at {closesAt}" : $"{lastOutcome}. Next candle closes at {closesAt}";

    /// <summary>What it says for an agent that does not run: how its last cycle ended.</summary>
    public static string LastCycle(string outcome) => $"Last cycle: {outcome}";

    /// <summary>What a station does at the moment, as a word, for whoever does not see its mark (NFR-USA-1).</summary>
    public static string Describe(StationState state) => state switch
    {
        StationState.Working => "working",
        StationState.Done => "done",
        StationState.Failed => "failed",
        StationState.Skipped => "not needed",
        _ => "waiting",
    };
}
