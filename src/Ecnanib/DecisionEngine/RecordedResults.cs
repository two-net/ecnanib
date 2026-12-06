namespace Ecnanib.DecisionEngine;

/// <summary>
/// Reads what a role answered back from the record of its call: the one line of JSON that the
/// call of a valid answer keeps, as the result that the validation made of it then. So what a
/// page shows of a recorded cycle is the same typed result that its cycle went on with, and not
/// text that the page reads for itself. See "The progress of a cycle" in docs/cycles.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It makes no result itself.</b> Only what validates an answer makes one (NFR-SEC-6,
/// NFR-SEC-7): it hands what a call recorded to <see cref="RoleResults"/>, which holds it again
/// to the schema of its role and to the ranges of its values. So whatever holds a result holds
/// an answer that is inside both, read back or not.
/// </para>
/// <para>
/// <b>What a result was held to as its cycle ran, and what is with the call no longer, is not
/// asked again.</b> A plan was held to what a plan may do for its agent, as the prompt stated
/// the agent (FR-CYC-4 to FR-CYC-7): the agent of then is not with the call. An answer was
/// screened for what a prompt never holds as it was kept (FR-PRM-9), and no prompt is made of
/// what is read here. Whoever asks says which calls were valid: see <see cref="RoleValidation"/>.
/// A review is held to the plan that it reviewed, which the same record has.
/// </para>
/// <para>
/// <b>What does not read as a result is none,</b> and nothing here throws: a call that kept no
/// answer, a row that nothing of the application wrote, and an answer that a range which has
/// changed since leaves outside. Its cycle is then shown without that result, as one is whose
/// calls are kept no longer (NFR-DAT-5).
/// </para>
/// <para>
/// <b>Nothing of a result that is read here goes on to an order.</b> A cycle decides on what
/// <see cref="IRoleResults"/> validated as it ran, and this reads for a page alone.
/// </para>
/// </remarks>
internal static class RecordedResults
{
    /// <summary>The report of the Market Analyst that a call recorded, or null when the answer does not read as one.</summary>
    /// <param name="result">What the call recorded: <see cref="RoleOutput.Result"/> of a call that was valid.</param>
    public static MarketReport? Market(string? result) => RoleResults.RecordedMarketReport(result);

    /// <summary>What the Sentiment Analyst answered in a call that was recorded, or null when the answer does not read as that.</summary>
    /// <param name="result">What the call recorded: <see cref="RoleOutput.Result"/> of a call that was valid.</param>
    public static SentimentRead? Sentiment(string? result) => RoleResults.RecordedSentiment(result);

    /// <summary>
    /// The plan of the Strategist that a call recorded, or null when the answer does not read as
    /// one. It is not held again to what a plan may do for its agent: the agent of then is not
    /// there to ask.
    /// </summary>
    /// <param name="result">What the call recorded: <see cref="RoleOutput.Result"/> of a call that was valid.</param>
    public static TradePlan? Plan(string? result) => RoleResults.RecordedPlan(result);

    /// <summary>
    /// The review of the Risk Manager that a call recorded, or null when the answer does not
    /// read as one of the plan: a review reduces the risk fraction of its plan only to less
    /// than it is (FR-TEAM-7).
    /// </summary>
    /// <param name="result">What the call recorded: <see cref="RoleOutput.Result"/> of a call that was valid.</param>
    /// <param name="plan">The plan that was reviewed, as the record of its call reads.</param>
    public static RiskReview? Review(string? result, TradePlan plan) => RoleResults.RecordedReview(result, plan);
}
