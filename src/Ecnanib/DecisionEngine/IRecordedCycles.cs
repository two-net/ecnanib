using Ecnanib.Catalog;
using Ecnanib.Platform.Persistence;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// Reads the cycles that were recorded for an agent, each as a complete record: the summary of
/// its data package, every call of a role, the checks of the Risk Guard, its orders, and its
/// outcome (FR-CYC-10). Its user views a cycle as a timeline. See "The timeline" in docs/team.md.
/// </summary>
/// <remarks>
/// It takes the user by id, and not from a request: the Decision Engine may not use Accounts.
/// Whatever serves the request hands over the user who is signed in, and a cycle of anyone else
/// is not found (NFR-SEC-3). It only reads.
/// </remarks>
public interface IRecordedCycles
{
    /// <summary>The latest cycles of an agent of a user, latest close first.</summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<CycleHistory> LatestAsync(Guid userId, Guid agentId, CancellationToken cancellationToken);

    /// <summary>
    /// One cycle of an agent of a user, as a complete record, or null when that user has no such
    /// cycle of that agent: one of another user, and one of another agent, are not found.
    /// </summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cycleId">The cycle.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<CycleRecord?> FindAsync(Guid userId, Guid agentId, Guid cycleId, CancellationToken cancellationToken);

    /// <summary>
    /// The latest cycles of the agents of a user in one mode, latest close first: the recent
    /// decisions that the dashboard lists for that mode (FR-RPT-1).
    /// </summary>
    /// <remarks>
    /// <para>
    /// <b>A cycle is of the mode that its agent was in then,</b> which its row says, and not of
    /// the mode that the agent is in now: what was decided in Demo is never listed under Live
    /// (FR-BIN-11).
    /// </para>
    /// <para>
    /// <b>A test cycle is not among them.</b> Its user ran it to see what the team would
    /// decide, and it placed no orders (FR-CYC-12): it is on the list of the cycles of its
    /// agent, and is no decision that anything followed from.
    /// </para>
    /// <para>
    /// <b>Each says why it ended as it did,</b> as far as its record says: what its plan does
    /// and the rationale of its Strategist, a role that gave no valid result, and why it placed
    /// no entry. See <see cref="CycleReason"/>. The calls of its roles are read for it once,
    /// for all the cycles, by owner as the cycles are.
    /// </para>
    /// </remarks>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="mode">The mode.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns><see cref="RecentCycle.Shown"/> cycles at the most.</returns>
    Task<IReadOnlyList<RecentCycle>> LatestOfUserAsync(Guid userId, TradingMode mode, CancellationToken cancellationToken);

    /// <summary>
    /// The latest cycles of an agent of a user, latest close first, each as a complete record:
    /// the decisions that the screen of the agent shows with every role's output and the Risk
    /// Guard result (FR-RPT-2).
    /// </summary>
    /// <remarks>
    /// <para>
    /// <b>A test cycle is not among them,</b> as it is not among the recent decisions of the
    /// dashboard: it is no decision that anything followed from (FR-CYC-12). It is on the list
    /// of the cycles of its agent.
    /// </para>
    /// <para>
    /// <b>Each says the mode that its agent was in then</b> (FR-BIN-11). The records are read at
    /// one moment, and each is what <see cref="FindAsync"/> answers for its cycle.
    /// </para>
    /// </remarks>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="count">How many cycles at the most: see <see cref="CycleRecord.Detailed"/>.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<IReadOnlyList<CycleRecord>> LatestRecordsAsync(Guid userId, Guid agentId, int count, CancellationToken cancellationToken);

    /// <summary>
    /// The latest cycles of an agent of a user, latest close first, each as a complete record,
    /// with its test cycles among them where whoever asks says so: the cycle that the screen of
    /// the agent shows while its team is at rest is the last one that was recorded, whatever
    /// started it, and a list of the decisions of an agent may show its test cycles as well.
    /// </summary>
    /// <remarks>
    /// <para>
    /// <b>A test cycle is told apart by its kind</b> (FR-CYC-12): <see cref="CycleRecord.Kind"/>.
    /// It has no orders, whatever its team decided. Cycles for one close stand in the order
    /// that they started in, the one that started last first, as the cycles of an agent are
    /// listed.
    /// </para>
    /// <para>
    /// <b>Without its test cycles, it is the read above:</b> the same cycles, each as the same
    /// record. Every record is asked for by owner, and says the mode that its agent was in then
    /// (FR-BIN-11).
    /// </para>
    /// </remarks>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="count">
    /// How many cycles at the most, 1 or more. Each is a complete record, with what every role
    /// answered: a page asks for as many as it shows, which is <see cref="CycleRecord.Detailed"/>
    /// on the screen of an agent, and some more for a list of its decisions.
    /// </param>
    /// <param name="includeTests">Whether the test cycles of the agent are among them.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<IReadOnlyList<CycleRecord>> LatestRecordsAsync(
        Guid userId, Guid agentId, int count, bool includeTests, CancellationToken cancellationToken);
}

/// <summary>A cycle of one of the agents of a user, as a list of the latest cycles of several agents names it.</summary>
/// <param name="AgentId">The agent whose cycle it is.</param>
/// <param name="Cycle">The cycle.</param>
/// <param name="Reason">
/// Why the cycle ended as it did, as far as its record says. Null where whatever lists the
/// cycle read none.
/// </param>
public sealed record RecentCycle(Guid AgentId, CycleListing Cycle, CycleReason? Reason = null)
{
    /// <summary>How many cycles of a mode the dashboard lists.</summary>
    public const int Shown = 10;
}

/// <summary>
/// Why a cycle ended as it did, as one line of a list says it (FR-RPT-1): what the plan of its
/// Strategist does, with the rationale that the Strategist gave, the role that gave no valid
/// result, and why no entry was placed. It holds the values of the record and the model's own
/// rationale, and no words of the service: what a page says of them is the page's.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is read from the calls of the cycle,</b> which are kept for fewer days than the cycle
/// is (NFR-DAT-5): a cycle whose calls are kept no longer says no plan, no rationale, and no
/// role, and a line then says its outcome alone. See docs/retention.md.
/// </para>
/// <para>
/// <b>The plan is the one that was validated then,</b> read from the record of its call, and
/// validated no further.
/// </para>
/// </remarks>
/// <param name="Action">What the plan of the Strategist does, or null: the Strategist gave no valid plan, or its call is kept no longer.</param>
/// <param name="Rationale">Why, in the Strategist's words, or null where <paramref name="Action"/> is.</param>
/// <param name="Failed">
/// A role that was called and gave no valid result, also when it was called once more
/// (FR-TEAM-9), or null when every role that was called gave one. It is the role whose cycle
/// ended with it: the first of the Market Analyst, the Strategist, and the Risk Manager that
/// gave none. A Sentiment Analyst that gave none is named when no other role is: its cycle went
/// on, with sentiment marked unavailable.
/// </param>
/// <param name="NoEntry">Why no entry was placed for a plan to open a position that the Risk Guard accepted, or null.</param>
public sealed record CycleReason(PlanAction? Action, string? Rationale, Role? Failed, NoEntryReason? NoEntry);

/// <summary>The cycles of an agent that a page lists.</summary>
/// <param name="Total">How many cycles are recorded for the agent.</param>
/// <param name="Cycles">The latest of them, latest close first.</param>
public sealed record CycleHistory(int Total, IReadOnlyList<CycleListing> Cycles);

/// <summary>One cycle of an agent, as a list names it.</summary>
/// <param name="Id">The id of the cycle.</param>
/// <param name="ClosedAt">The close of the candle that the cycle was for.</param>
/// <param name="Mode">The mode that the agent was in then, which stays as it was when the agent is switched (FR-BIN-11).</param>
/// <param name="StartedAt">When the cycle started.</param>
/// <param name="EndedAt">When it ended.</param>
/// <param name="Outcome">How it ended.</param>
/// <param name="Kind">What started it: the close of its candle, or its user, who ran it as a test (FR-CYC-12).</param>
public sealed record CycleListing(
    Guid Id,
    DateTimeOffset ClosedAt,
    TradingMode Mode,
    DateTimeOffset StartedAt,
    DateTimeOffset EndedAt,
    CycleOutcome Outcome,
    CycleKind Kind = CycleKind.Scheduled);

/// <summary>One cycle, as a complete record (FR-CYC-10).</summary>
/// <param name="Id">The id of the cycle.</param>
/// <param name="ClosedAt">The close of the candle that the cycle was for.</param>
/// <param name="Mode">The mode that the agent was in then (FR-BIN-11).</param>
/// <param name="StartedAt">When the cycle started.</param>
/// <param name="EndedAt">When it ended.</param>
/// <param name="Outcome">How it ended: the decision of its team, or why it made none.</param>
/// <param name="DataPackage">The summary of the data package that its team decided on, or null for a cycle that kept none.</param>
/// <param name="Calls">Every call of a role, in the order the calls were made.</param>
/// <param name="Checks">What the Risk Guard made of what went on of the plan, in the order of the checks. Empty when nothing went on.</param>
/// <param name="Orders">The orders that the cycle placed, in the order they were written, each as it is now. Empty when it placed none.</param>
/// <param name="NoEntry">Why no entry was placed for a plan to open a position that the Risk Guard accepted, or null.</param>
/// <param name="Kind">
/// What started it: the close of its candle, or its user, who ran it as a test. A test cycle
/// placed no orders, whatever its team decided (FR-CYC-12).
/// </param>
public sealed record CycleRecord(
    Guid Id,
    DateTimeOffset ClosedAt,
    TradingMode Mode,
    DateTimeOffset StartedAt,
    DateTimeOffset EndedAt,
    CycleOutcome Outcome,
    DataPackageSummary? DataPackage,
    IReadOnlyList<RoleCallView> Calls,
    IReadOnlyList<RiskCheckView> Checks,
    IReadOnlyList<CycleOrderView> Orders,
    NoEntryReason? NoEntry,
    CycleKind Kind = CycleKind.Scheduled)
{
    /// <summary>How many of the latest cycles of an agent its screen shows as complete records (FR-RPT-2).</summary>
    public const int Detailed = 5;
}

/// <summary>One call of a role in a cycle, as its user reads it (FR-TEAM-8).</summary>
/// <param name="Role">The role that was called.</param>
/// <param name="Attempt">Which call of the role in its cycle: 1, or 2 for the one that was made once more.</param>
/// <param name="ProviderName">The name of the provider of the model, as users read it.</param>
/// <param name="ModelIdentifier">The identifier that the provider gives the model.</param>
/// <param name="ModelName">The name that the provider gives the model for people to read, or null when it gives none.</param>
/// <param name="Templates">
/// The versions of the templates that the prompt of the call was composed from, in the order of
/// the prompt: the instructions of the role, and the modules of the market, the timeframe, and
/// the profile (FR-PRM-6).
/// </param>
/// <param name="CalledAt">When the call was made.</param>
/// <param name="LatencyMs">How long it took, in whole milliseconds.</param>
/// <param name="InputTokens">The tokens of the prompt, as the provider counted them, or null when it did not say.</param>
/// <param name="OutputTokens">The tokens of the answer, or null when the provider did not say.</param>
/// <param name="LiveSearches">How many live searches the provider ran, for a call that offered one. Null for a call that offered none.</param>
/// <param name="Outcome">How the call ended.</param>
/// <param name="Validation">What the validation made of the answer.</param>
/// <param name="Rejection">Why the answer was rejected, as a field of the schema and a rule, or null.</param>
/// <param name="Result">What the model answered, on one line of JSON, or null for a call whose answer is not kept.</param>
public sealed record RoleCallView(
    Role Role,
    int Attempt,
    string ProviderName,
    string ModelIdentifier,
    string? ModelName,
    IReadOnlyList<TemplateVersion> Templates,
    DateTimeOffset CalledAt,
    int LatencyMs,
    int? InputTokens,
    int? OutputTokens,
    int? LiveSearches,
    RoleCallOutcome Outcome,
    RoleValidation Validation,
    string? Rejection,
    string? Result);

/// <summary>A version of a prompt template that a call used.</summary>
/// <param name="Kind">Whether it is the instructions of a role, or the module of a market, a timeframe, or the profile.</param>
/// <param name="Subject">Which one of that kind, such as <c>Strategist</c> or <c>15m</c>.</param>
/// <param name="Version">The version, which is never changed.</param>
public sealed record TemplateVersion(PromptTemplateKind Kind, string Subject, int Version);

/// <summary>An order that a cycle placed, as its user reads it, and as it is now.</summary>
/// <param name="Purpose">What it is for.</param>
/// <param name="Type">The kind of order.</param>
/// <param name="Side">Whether it buys or sells.</param>
/// <param name="Symbol">The symbol that it was placed in.</param>
/// <param name="Price">The price that a stop is triggered at, or the price of an entry at a price. Null for an order at the market.</param>
/// <param name="StopLoss">Of an entry: the stop-loss of the position that it opens.</param>
/// <param name="TakeProfit">Of an entry: the take-profit of that position.</param>
/// <param name="Quantity">How much it is for.</param>
/// <param name="Status">What has become of it.</param>
/// <param name="ExecutedQuantity">How much of it is executed, as far as the exchange has said.</param>
/// <param name="AveragePrice">The average price of what is executed, or null when nothing is.</param>
/// <param name="ClientOrderId">The identifier that the order carries at the exchange.</param>
/// <param name="ExchangeOrderId">The id that the exchange knows it by, or null while it has said none.</param>
/// <param name="CreatedAt">When its row was written, before it was sent.</param>
/// <param name="UpdatedAt">When its status last changed.</param>
public sealed record CycleOrderView(
    OrderPurpose Purpose,
    OrderType Type,
    OrderSide Side,
    string Symbol,
    decimal? Price,
    decimal? StopLoss,
    decimal? TakeProfit,
    decimal Quantity,
    OrderStatus Status,
    decimal ExecutedQuantity,
    decimal? AveragePrice,
    string ClientOrderId,
    string? ExchangeOrderId,
    DateTimeOffset CreatedAt,
    DateTimeOffset UpdatedAt);

/// <summary>Reads the recorded cycles of an agent, of the user that it is asked for.</summary>
internal sealed class RecordedCycles(IDbContextFactory<EcnanibDbContext> contexts, ICatalogModels models) : IRecordedCycles
{
    /// <summary>How many cycles a page lists.</summary>
    public const int Shown = 50;

    public async Task<CycleHistory> LatestAsync(Guid userId, Guid agentId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: a cycle of another user's agent is not found.
        var ofAgent = context.Set<DecisionCycle>().AsNoTracking().OwnedBy(userId).Where(cycle => cycle.AgentId == agentId);

        var total = await ofAgent.CountAsync(cancellationToken);
        var latest = await ofAgent
            .OrderByDescending(cycle => cycle.ClosedAt)
            .ThenByDescending(cycle => cycle.StartedAt)
            .Take(Shown)
            .Select(cycle => new CycleListing(cycle.Id, cycle.ClosedAt, cycle.Mode, cycle.StartedAt, cycle.EndedAt, cycle.Outcome, cycle.Kind))
            .ToListAsync(cancellationToken);

        return new CycleHistory(total, latest);
    }

    public async Task<IReadOnlyList<RecentCycle>> LatestOfUserAsync(Guid userId, TradingMode mode, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner, and by the mode that each cycle says: an index of the cycles of a
        // user in a mode, in the order of their closes, gives the latest of them.
        var latest = await context.Set<DecisionCycle>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(cycle => cycle.Mode == mode && cycle.Kind == CycleKind.Scheduled)
            .OrderByDescending(cycle => cycle.ClosedAt)
            .ThenByDescending(cycle => cycle.StartedAt)
            .Take(RecentCycle.Shown)
            .Select(cycle => new
            {
                cycle.AgentId, cycle.Id, cycle.ClosedAt, cycle.Mode, cycle.StartedAt, cycle.EndedAt, cycle.Outcome, cycle.Kind, cycle.NoEntry,
            })
            .ToListAsync(cancellationToken);

        if (latest.Count == 0)
        {
            return [];
        }

        // The calls of those cycles, read once for all of them, and by owner as the cycles
        // are: which role was called, what the validation made of each call, and of all that
        // the models answered the valid plan of the Strategist alone, which says why.
        var ids = latest.Select(cycle => cycle.Id).ToList();
        var calls = (await context.Set<RoleOutput>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(output => ids.Contains(output.CycleId))
            .Select(output => new CycleCall(
                output.CycleId,
                output.Role,
                output.Attempt,
                output.Validation,
                output.Role == Role.Strategist && output.Validation == RoleValidation.Valid ? output.Result : null))
            .ToListAsync(cancellationToken))
            .ToLookup(call => call.CycleId);

        return
        [
            .. latest.Select(cycle => new RecentCycle(
                cycle.AgentId,
                new CycleListing(cycle.Id, cycle.ClosedAt, cycle.Mode, cycle.StartedAt, cycle.EndedAt, cycle.Outcome, cycle.Kind),
                ReasonOf([.. calls[cycle.Id]], cycle.NoEntry))),
        ];
    }

    /// <summary>
    /// Why a cycle ended as it did, from its calls and from what its row says of its entry. A
    /// cycle whose calls are kept no longer has none, and says what its row says alone.
    /// </summary>
    private static CycleReason ReasonOf(IReadOnlyList<CycleCall> calls, NoEntryReason? noEntry)
    {
        // The plan as it was validated then, which is read and validated no further.
        var plan = RecordedResults.Plan(
            calls.Where(call => call.Role == Role.Strategist && call.Plan is not null).OrderBy(call => call.Attempt).LastOrDefault()?.Plan);

        // The roles that were called and gave no valid result, in the order of the roles. A
        // role that the cycle never came to was not called, and has not failed.
        Role[] failed =
        [
            .. calls
                .GroupBy(call => call.Role)
                .Where(ofRole => ofRole.All(call => call.Validation != RoleValidation.Valid))
                .Select(ofRole => ofRole.Key)
                .Order(),
        ];

        // A cycle ends with the first role other than the Sentiment Analyst that gives none
        // (FR-TEAM-9), so that is the role that says why. Without its Sentiment Analyst a
        // cycle goes on: that role is named when no other is.
        Role? ended = failed.Where(role => role != Role.SentimentAnalyst).Select(role => (Role?)role).FirstOrDefault();

        return new CycleReason(
            plan?.Action,
            plan?.Rationale,
            ended ?? (failed.Length > 0 ? failed[0] : null),
            noEntry);
    }

    /// <summary>What is read of a call of a role for the reason of its cycle.</summary>
    /// <param name="CycleId">The cycle.</param>
    /// <param name="Role">The role that was called.</param>
    /// <param name="Attempt">Which call of the role in its cycle.</param>
    /// <param name="Validation">What the validation made of its answer.</param>
    /// <param name="Plan">The answer of a valid call of the Strategist, and null for every other call.</param>
    private sealed record CycleCall(Guid CycleId, Role Role, int Attempt, RoleValidation Validation, string? Plan);

    public async Task<CycleRecord?> FindAsync(Guid userId, Guid agentId, Guid cycleId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The parts of a record are rows of four tables, and an order of the cycle may be
        // written to while they are read: they are read as they were at one moment.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        // Everything is asked for by owner. A cycle of another user is not found, and neither
        // is one of another agent of the same user: the page of an agent shows its own cycles.
        var cycle = await context.Set<DecisionCycle>()
            .AsNoTracking()
            .OwnedBy(userId)
            .SingleOrDefaultAsync(stored => stored.Id == cycleId && stored.AgentId == agentId, cancellationToken);

        return cycle is null ? null : (await CycleRecordViews.OfAsync(context, userId, [cycle], models, called: [], cancellationToken))[0];
    }

    public Task<IReadOnlyList<CycleRecord>> LatestRecordsAsync(Guid userId, Guid agentId, int count, CancellationToken cancellationToken) =>
        LatestRecordsAsync(userId, agentId, count, includeTests: false, cancellationToken);

    public async Task<IReadOnlyList<CycleRecord>> LatestRecordsAsync(
        Guid userId, Guid agentId, int count, bool includeTests, CancellationToken cancellationToken)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(count, 1);

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The cycles and the parts of their records as they were at one moment, as one record is read.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        // Asked for by owner: a cycle of another user's agent is not found. A test cycle is no
        // decision that anything followed from, and is among them only for whoever says so.
        var latest = await context.Set<DecisionCycle>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(cycle => cycle.AgentId == agentId && (includeTests || cycle.Kind == CycleKind.Scheduled))
            .OrderByDescending(cycle => cycle.ClosedAt)
            .ThenByDescending(cycle => cycle.StartedAt)
            .Take(count)
            .ToListAsync(cancellationToken);

        return await CycleRecordViews.OfAsync(context, userId, latest, models, called: [], cancellationToken);
    }
}

/// <summary>
/// Makes cycles the complete records that their user reads (FR-CYC-10): for the timeline of a
/// cycle, for the decisions on the screen of an agent (FR-RPT-2), and for the export of the
/// decisions of a user (FR-RPT-4). The three say the same of a cycle, because one rule makes all.
/// </summary>
internal static class CycleRecordViews
{
    // A call points at its model with a key that keeps the model from being deleted, so these
    // are words for a row that nothing of the application wrote.
    internal const string UnknownProvider = "a provider that is not in the catalog";
    internal const string UnknownModel = "a model that is not in the catalog";

    /// <summary>
    /// The complete records of some cycles of a user, in the order the cycles are given in. Each
    /// table is read once for all of them, with the context that it is given, in the snapshot
    /// that the context holds.
    /// </summary>
    /// <param name="context">The context that the cycles were read with.</param>
    /// <param name="userId">The user whose cycles they are: every part of a record is asked for by owner as well.</param>
    /// <param name="cycles">The cycles, of one agent or of several.</param>
    /// <param name="models">What names the model of a call, and its provider.</param>
    /// <param name="called">
    /// The models that were looked up before, which whoever reads many cycles in parts keeps
    /// from one part to the next. It is added to.
    /// </param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    public static async Task<IReadOnlyList<CycleRecord>> OfAsync(
        EcnanibDbContext context,
        Guid userId,
        IReadOnlyList<DecisionCycle> cycles,
        ICatalogModels models,
        Dictionary<Guid, CatalogModel?> called,
        CancellationToken cancellationToken)
    {
        if (cycles.Count == 0)
        {
            return [];
        }

        var ids = cycles.Select(cycle => cycle.Id).ToList();
        var byId = cycles.ToDictionary(cycle => cycle.Id);

        var outputs = (await context.Set<RoleOutput>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(output => ids.Contains(output.CycleId))
            .ToListAsync(cancellationToken))
            .ToLookup(output => output.CycleId);

        var checks = await context.Set<RiskCheck>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(check => ids.Contains(check.CycleId))
            .OrderBy(check => check.Sequence)
            .ToListAsync(cancellationToken);

        // An order names its cycle by the id alone, so it is an order of the cycle only when
        // it is of the agent of the cycle as well.
        var orders = (await context.Set<Order>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(order => order.CycleId != null && ids.Contains(order.CycleId.Value))
            .OrderBy(order => order.CreatedAt)
            .ThenBy(order => order.Id)
            .ToListAsync(cancellationToken))
            .Where(order => byId[order.CycleId!.Value].AgentId == order.AgentId)
            .ToLookup(order => order.CycleId!.Value);

        // The versions of the templates that the calls used. A version is never changed, and
        // its text is not read here: the page of the prompts shows what an agent uses now.
        var templateIds = outputs
            .SelectMany(ofCycle => ofCycle)
            .SelectMany(output => new[] { output.RoleTemplateId, output.MarketTemplateId, output.TimeframeTemplateId, output.ProfileTemplateId })
            .Distinct()
            .ToList();
        var templates = await context.Set<PromptTemplate>()
            .AsNoTracking()
            .Where(template => templateIds.Contains(template.Id))
            .Select(template => new { template.Id, template.Kind, template.Subject, template.Version })
            .ToDictionaryAsync(template => template.Id, template => new TemplateVersion(template.Kind, template.Subject, template.Version), cancellationToken);

        // The checks of each cycle in their order, each with the close, the mode, and the kind of its cycle.
        var guarded = (await RiskCheckViews.OfAsync(
            context,
            userId,
            [.. checks.Select(check => (check, byId[check.CycleId].ClosedAt, byId[check.CycleId].Mode, byId[check.CycleId].Kind))],
            cancellationToken))
            .ToLookup(check => check.CycleId);

        // A model of the catalog is never deleted, so a call finds the one that it was made
        // with, and its provider, for good.
        foreach (var modelId in outputs.SelectMany(ofCycle => ofCycle).Select(output => output.ModelId).Distinct())
        {
            if (!called.ContainsKey(modelId))
            {
                called[modelId] = await models.FindAsync(modelId, cancellationToken);
            }
        }

        return
        [
            .. cycles.Select(cycle => new CycleRecord(
                cycle.Id,
                cycle.ClosedAt,
                cycle.Mode,
                cycle.StartedAt,
                cycle.EndedAt,
                cycle.Outcome,
                DataPackageSummary.Read(cycle.DataPackage),
                [
                    // In the order the calls were made. The two analysts are called at the same
                    // moment: they stand in the order of the roles.
                    .. outputs[cycle.Id]
                        .OrderBy(output => output.CalledAt)
                        .ThenBy(output => output.Role)
                        .ThenBy(output => output.Attempt)
                        .Select(output => new RoleCallView(
                            output.Role,
                            output.Attempt,
                            called[output.ModelId]?.ProviderName ?? UnknownProvider,
                            called[output.ModelId]?.Identifier ?? UnknownModel,
                            called[output.ModelId]?.DisplayName,
                            [
                                .. new[] { output.RoleTemplateId, output.MarketTemplateId, output.TimeframeTemplateId, output.ProfileTemplateId }
                                    .Where(templates.ContainsKey)
                                    .Select(id => templates[id]),
                            ],
                            output.CalledAt,
                            output.LatencyMs,
                            output.InputTokens,
                            output.OutputTokens,
                            output.LiveSearches,
                            output.Outcome,
                            output.Validation,
                            output.Rejection,
                            output.Result)),
                ],
                [.. guarded[cycle.Id]],

                // By the one rule of what is said of an order of a cycle, which what reads the
                // orders of a cycle that still runs goes by as well: see IOrderRecords.
                [.. orders[cycle.Id].Select(AgentOrderViews.OfCycle)],
                cycle.NoEntry,
                cycle.Kind)),
        ];
    }
}
