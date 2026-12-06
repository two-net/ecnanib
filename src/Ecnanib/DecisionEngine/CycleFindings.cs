using Ecnanib.RiskGuard;
using Ecnanib.Shared;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// What a cycle has found: the valid result of each role of its team, what goes on of its plan
/// to the Risk Guard, what each check of the Risk Guard made of that, and why no entry was
/// placed where none was. A cycle that runs says it with what there is so far (FR-NTF-2,
/// FR-ANI-1), and a cycle that is recorded says the same from its record (FR-CYC-10): so a page
/// shows a cycle in one way, whether it runs, ended a moment ago, or was recorded long ago. See
/// "The progress of a cycle" in docs/cycles.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It holds results that were validated, and no others.</b> Each is the typed result that
/// <see cref="IRoleResults"/> made of an answer as the cycle ran, or the one that the same
/// validation reads the record of a valid call as. An answer that was rejected is in the record
/// of its call, and not here.
/// </para>
/// <para>
/// <b>It holds no words of the service.</b> It has the typed values, and the rationale that each
/// role wrote: what a page says of them is the page's own.
/// </para>
/// <para>
/// <b>It decides nothing.</b> A cycle goes on with what its roles gave as it ran, and nothing
/// reads a plan from here to make an order of it (NFR-SEC-6).
/// </para>
/// </remarks>
/// <param name="Market">The report of the Market Analyst. Null while it has given none, and when it gave no valid result.</param>
/// <param name="Sentiment">
/// What the Sentiment Analyst answered, with the mark of the service. Null while it has given
/// nothing, and when it gave no valid result: the cycle then goes on with sentiment marked
/// unavailable (FR-TEAM-9).
/// </param>
/// <param name="Plan">The plan of the Strategist, as it was planned. Null while there is none, and when the Strategist gave no valid result.</param>
/// <param name="Review">
/// The review of the Risk Manager. Null while there is none, for a plan that is not reviewed, and
/// when the Risk Manager gave no valid result.
/// </param>
/// <param name="GoesOn">
/// The plan that goes on to the Risk Guard: the plan of the Strategist, with a lower risk
/// fraction when the Risk Manager reduced it, and the close alone of a reverse whose decision is
/// stale (FR-CYC-9). Null while the team has not decided, and when nothing goes on.
/// </param>
/// <param name="Checks">
/// What the Risk Guard made of what goes on, in the order of the checks. Empty while it has
/// checked nothing, and when nothing went on.
/// </param>
/// <param name="NoEntry">
/// Why no entry was placed for a plan to open a position that the Risk Guard accepted, or null.
/// A cycle that runs says it as it ends.
/// </param>
public sealed record CycleFindings(
    MarketReport? Market,
    SentimentFinding? Sentiment,
    TradePlan? Plan,
    RiskReview? Review,
    TradePlan? GoesOn,
    IReadOnlyList<GuardFinding> Checks,
    NoEntryReason? NoEntry)
{
    /// <summary>
    /// What a recorded cycle found, in the shape that a cycle says while it runs: the same
    /// results, the same plan that went on, and the same checks.
    /// </summary>
    /// <remarks>
    /// <para>
    /// <b>The results are read from the calls that were valid,</b> by what validates an answer,
    /// which holds each again to its schema and its ranges: see <see cref="RecordedResults"/>.
    /// A cycle whose calls are kept no longer has none of them (NFR-DAT-5): it has its checks,
    /// and why it placed no entry.
    /// </para>
    /// <para>
    /// <b>What went on is what the outcome of the cycle says of its plan.</b> The record of a
    /// cycle that an error or a stop ended while the Risk Guard checked what went on does not
    /// say what its team had decided: what went on is then what the plan and the review make,
    /// as <see cref="PlanReview"/> does.
    /// </para>
    /// </remarks>
    /// <param name="record">The record of the cycle, of a test cycle as of any other.</param>
    public static CycleFindings Of(CycleRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        var searched = ValidCall(record, Role.SentimentAnalyst);
        var plan = RecordedResults.Plan(ValidCall(record, Role.Strategist)?.Result);

        // A review is of a plan, and is held to it: without the plan, there is nothing that it reviewed.
        var review = plan is null ? null : RecordedResults.Review(ValidCall(record, Role.RiskManager)?.Result, plan);
        var goesOn = WentOn(record.Outcome, plan, review);

        return new CycleFindings(
            RecordedResults.Market(ValidCall(record, Role.MarketAnalyst)?.Result),

            // The mark is the service's: the row of a call that offered a search says how many
            // searches the provider ran, and of a call that offered none it says nothing.
            RecordedResults.Sentiment(searched?.Result) is { } read ? new SentimentFinding(read, searched!.LiveSearches > 0) : null,
            plan,
            review,
            goesOn,
            [
                .. record.Checks
                    .OrderBy(check => check.Sequence)
                    .Select(check => GuardFinding.Of(
                        check.Sequence, check.Action, check.Verdict, check.Rules, check.Quantity, check.Leverage, check.EntryPrice, goesOn)),
            ],
            record.NoEntry);
    }

    /// <summary>The call of a role that gave its valid result. A role has one at the most: it is not called again after it.</summary>
    private static RoleCallView? ValidCall(CycleRecord record, Role role) =>
        record.Calls.LastOrDefault(call => call.Role == role && call.Validation == RoleValidation.Valid);

    /// <summary>
    /// What went on of the plan of a recorded cycle, by the rules that a cycle decides by as it
    /// runs: <see cref="StaleLimit"/> for a decision that was stale, and <see cref="PlanReview"/>
    /// for every other.
    /// </summary>
    private static TradePlan? WentOn(CycleOutcome outcome, TradePlan? plan, RiskReview? review)
    {
        if (plan is null)
        {
            return null;
        }

        // The decision was stale: of a reverse the close goes on, and of every other plan
        // that opens a position nothing does, whatever a review said.
        if (outcome == CycleOutcome.Stale && plan.OpensPosition)
        {
            return StaleLimit.Of(plan).GoesOn;
        }

        // The review was held to the plan as it was read back, so it reduces the plan only to
        // less risk than was planned. Without a review, a plan that opens a position goes nowhere.
        return PlanReview.Of(plan, review).GoesOn;
    }
}

/// <summary>
/// What the Sentiment Analyst answered in a cycle, marked by the service with whether it rests
/// on live data (FR-CYC-3). See "Live search" in docs/cycles.md.
/// </summary>
/// <param name="Read">What the model answered. What it says of live data itself decides nothing.</param>
/// <param name="LiveData">
/// Whether the report rests on live data: its call offered the model a live search, and the
/// provider ran at least one. It is the mark of <see cref="SentimentReport.LiveData"/>.
/// </param>
public sealed record SentimentFinding(SentimentRead Read, bool LiveData);

/// <summary>
/// What one check of the Risk Guard made of the plan that went on in a cycle: the verdict, the
/// outcome of every rule (FR-RSK-9), and the size that the check computed for the order, with
/// the prices that it follows from (FR-RSK-5). See "The record of a check" in docs/risk-guard.md.
/// </summary>
/// <remarks>
/// What the order is worth, its margin, and what is lost at the stop-loss follow from the
/// quantity, the leverage, and the two prices. Where the liquidation is near is the estimate of
/// the Risk Guard, and no word of the exchange: see "The liquidation estimate" in
/// docs/risk-guard.md.
/// </remarks>
/// <param name="Sequence">Which check of its cycle: 1, or 2 for the close of a reverse that was rejected.</param>
/// <param name="Action">What the plan that was checked does.</param>
/// <param name="Verdict">Whether the plan goes on to the orders.</param>
/// <param name="Rules">The outcome of every rule, in the order of <see cref="GuardRule"/>.</param>
/// <param name="Quantity">
/// The quantity of the order that the plan opens, which the check computed. Zero when the facts
/// gave no order. Null for a plan that opens nothing, and when no size was computed.
/// </param>
/// <param name="Leverage">The leverage of that order: 1 on Spot. Null where the quantity is.</param>
/// <param name="EntryPrice">
/// The price that the check took the plan to enter at, which the size was computed at: the limit
/// price of the plan, or for an entry at the market the price that the symbol last traded at.
/// Null for a plan that opens nothing, when that price was not known, and for a check that was
/// stored before the price was kept.
/// </param>
/// <param name="StopLoss">
/// The stop-loss of the plan that was checked: of the position that it opens, or the one that it
/// moves the stop-loss to. Null for a plan that names none, as one that closes a position, and
/// for a check of a recorded cycle whose plan is kept no longer: a check stores no stop-loss.
/// </param>
public sealed record GuardFinding(
    int Sequence,
    PlanAction Action,
    GuardVerdict Verdict,
    IReadOnlyList<RuleResult> Rules,
    decimal? Quantity,
    int? Leverage,
    decimal? EntryPrice,
    decimal? StopLoss)
{
    /// <summary>
    /// A check as a cycle says it, while it runs and from its record: the one rule for both, so
    /// the two say the same of a check.
    /// </summary>
    /// <param name="sequence">Which check of its cycle.</param>
    /// <param name="action">What the plan that was checked does.</param>
    /// <param name="verdict">The verdict.</param>
    /// <param name="rules">The outcome of every rule, in the order of the rules.</param>
    /// <param name="quantity">The quantity that the check computed.</param>
    /// <param name="leverage">The leverage that the check computed.</param>
    /// <param name="entryPrice">The price that the check took the plan to enter at.</param>
    /// <param name="goesOn">
    /// The plan that went on in the cycle. The plan that was checked is that plan, or the close
    /// alone of a reverse that was rejected, which names no stop-loss.
    /// </param>
    internal static GuardFinding Of(
        int sequence,
        PlanAction action,
        GuardVerdict verdict,
        IReadOnlyList<RuleResult> rules,
        decimal? quantity,
        int? leverage,
        decimal? entryPrice,
        TradePlan? goesOn) =>
        new(sequence, action, verdict, rules, quantity, leverage, entryPrice, goesOn is not null && goesOn.Action == action ? goesOn.StopLoss : null);
}
