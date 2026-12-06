using Ecnanib.Catalog;
using Ecnanib.Platform.Persistence;
using Ecnanib.Platform.Settings;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Experience;

/// <summary>
/// The measure and the strength score of each model in each role, market, and timeframe, from
/// what one user's agents did (FR-EXP-3, FR-EXP-4). Demo and Live are kept and scored separately
/// (FR-EXP-9). See "The strength score" in docs/experience.md.
/// </summary>
/// <remarks>
/// <para>
/// A slice is worked out each time it is asked for, and no aggregate is stored: from the scored
/// calls of the analysts, from the closed trades, which whatever keeps the positions hands over
/// through <see cref="IClosedTrades"/>, and from the shadow trades of the vetoed plans.
/// </para>
/// <para>
/// It takes the user by id, and not from a request: Experience may not use Accounts. Nothing of
/// what the agents of anyone else did is in an answer (NFR-SEC-3). It only reads.
/// </para>
/// <para>
/// <b>It takes its mode, and chooses none.</b> A slice is of one mode (FR-BIN-11). A screen
/// hands over the mode that it shows, and what recommends from the scores asks for each mode and
/// goes by <see cref="ExperienceBasis"/>, with the sample sizes of the slices.
/// </para>
/// </remarks>
public interface IRoleStrengths
{
    /// <summary>The slices of every model that something of the user counts for, in one mode.</summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="filter">Which slices are answered, and from how far back their samples are. Its mode is not gone by.</param>
    /// <param name="mode">The mode whose samples count.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<RoleStrengthView> OfUserAsync(Guid userId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken);

    /// <summary>
    /// The slices of one model, in one mode. The role of the filter is not gone by: every role
    /// that the model has a sample in is answered.
    /// </summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="modelId">The id of the model in the catalog.</param>
    /// <param name="filter">Which slices are answered, and from how far back their samples are. Its mode and its role are not gone by.</param>
    /// <param name="mode">The mode whose samples count.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<RoleStrengthView> OfModelAsync(
        Guid userId, Guid modelId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken);

    /// <summary>
    /// The strength of every model in one role, in one mode, each as one row: pooled over every
    /// market where none is chosen, and over every timeframe where none is. With both chosen, a
    /// row is the slice of that market and timeframe.
    /// </summary>
    /// <remarks>
    /// <b>A pooled row is an extension of the strength score of the specification,</b> which is
    /// per market and timeframe (FR-EXP-4), and a screen labels it as one. Its measure is worked
    /// out from the samples of all its slices together, and not from their measures, and the
    /// formula and the minimum sample are those of a slice. Every sample counts, however old.
    /// Nothing recommends from a pooled row: a recommendation is of one market and one timeframe.
    /// </remarks>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="role">The role.</param>
    /// <param name="market">The market, or null for every market together.</param>
    /// <param name="timeframe">The timeframe, or null for every timeframe together.</param>
    /// <param name="mode">The mode whose samples count.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns>
    /// One row for each model that has a sample in the role, by provider and then by identifier.
    /// Never by score: nothing is ranked.
    /// </returns>
    Task<IReadOnlyList<ModelStrength>> OfRoleAsync(
        Guid userId, Role role, Market? market, Timeframe? timeframe, TradingMode mode, CancellationToken cancellationToken);
}

/// <summary>
/// The strength scores of a user's models, in one mode, with what a screen says beside them. The
/// platform-wide board answers the same record, of the slices that enough users and samples
/// contribute to, and says none of what is left out: see <see cref="IBoardStrengths"/>.
/// </summary>
/// <param name="Mode">The mode whose samples the slices are of: one, and never both (FR-BIN-11).</param>
/// <param name="MinSamples">The sample size below which a slice has no score: <c>Experience:MinSamples</c>.</param>
/// <param name="Damping">The constant of the formula: <c>Experience:Damping</c>.</param>
/// <param name="Slices">Each slice that has a sample, by provider, by identifier, and then by role, market, and timeframe. Never by score: nothing is ranked.</param>
/// <param name="CallsAwaiting">How many calls of analysts are left out because the candles after them have not closed yet.</param>
/// <param name="CallsWithoutCandles">How many are left out because the candles after them could no longer be had.</param>
/// <param name="ShadowTradesOpen">How many shadow trades are left out because they have not ended yet.</param>
/// <param name="ShadowTradesWithoutResult">How many are left out because they ended with no result: not entered, rejected, or with no candles.</param>
public sealed record RoleStrengthView(
    TradingMode Mode,
    int MinSamples,
    int Damping,
    IReadOnlyList<RoleStrength> Slices,
    int CallsAwaiting,
    int CallsWithoutCandles,
    int ShadowTradesOpen,
    int ShadowTradesWithoutResult);

/// <summary>The strength of one model in one role, on one market and one timeframe: a slice (FR-EXP-4).</summary>
/// <param name="Model">The model, as the catalog has it.</param>
/// <param name="Role">The role.</param>
/// <param name="Market">The market.</param>
/// <param name="Timeframe">The timeframe.</param>
/// <param name="Measure">The measure of the role, with its sample size.</param>
/// <param name="Enough">Whether the slice has the minimum sample. One that has not shows "not enough data".</param>
/// <param name="Score">
/// The strength score, or null: for a slice below the minimum sample, and for one whose measure
/// cannot be said. A slice with no score is recommended from by nothing.
/// </param>
public sealed record RoleStrength(
    CatalogModel Model, Role Role, Market Market, Timeframe Timeframe, RoleMeasure Measure, bool Enough, decimal? Score)
{
    /// <summary>The slice of a measure: with its score where its sample is enough, and without one otherwise.</summary>
    /// <param name="model">The model.</param>
    /// <param name="role">The role.</param>
    /// <param name="market">The market.</param>
    /// <param name="timeframe">The timeframe.</param>
    /// <param name="measure">The measure of the role in the slice.</param>
    /// <param name="minSamples">The sample size below which a slice has no score: <c>Experience:MinSamples</c>.</param>
    /// <param name="damping">The constant of the formula: <c>Experience:Damping</c>.</param>
    public static RoleStrength Of(
        CatalogModel model, Role role, Market market, Timeframe timeframe, RoleMeasure measure, int minSamples, int damping)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(measure);

        return new RoleStrength(
            model,
            role,
            market,
            timeframe,
            measure,
            StrengthScore.IsEnough(measure.Samples, minSamples),
            StrengthScore.OfMeasure(measure, minSamples, damping));
    }
}

/// <summary>
/// The strength of one model in one role, pooled over whatever was left open: every market,
/// every timeframe, or both. It is an extension of the strength score of the specification,
/// which is per market and timeframe (FR-EXP-4), and is labelled as one wherever it is shown.
/// See "Pooled over markets and timeframes" in docs/experience.md.
/// </summary>
/// <param name="Model">The model, as the catalog has it.</param>
/// <param name="Role">The role.</param>
/// <param name="Measure">
/// The measure of the role, worked out from the samples of every slice that is pooled, taken
/// together, with their number. It is not the mean of the measures of the slices.
/// </param>
/// <param name="Enough">Whether the pooled sample is the minimum sample. A row that has not shows "not enough data".</param>
/// <param name="Score">
/// The strength score of the pooled measure, by the formula of a slice, or null: for a row below
/// the minimum sample, and for one whose measure cannot be said.
/// </param>
public sealed record ModelStrength(CatalogModel Model, Role Role, RoleMeasure Measure, bool Enough, decimal? Score)
{
    /// <summary>The row of a pooled measure: with its score where its sample is enough, and without one otherwise.</summary>
    /// <param name="model">The model.</param>
    /// <param name="role">The role.</param>
    /// <param name="measure">The measure of the role, from the samples that are pooled.</param>
    /// <param name="minSamples">The sample size below which a row has no score: <c>Experience:MinSamples</c>.</param>
    /// <param name="damping">The constant of the formula: <c>Experience:Damping</c>.</param>
    public static ModelStrength Of(CatalogModel model, Role role, RoleMeasure measure, int minSamples, int damping)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(measure);

        return new ModelStrength(
            model,
            role,
            measure,
            StrengthScore.IsEnough(measure.Samples, minSamples),
            StrengthScore.OfMeasure(measure, minSamples, damping));
    }
}

/// <summary>Works out the strength scores from what the user that it is asked for has.</summary>
internal sealed class RoleStrengths(
    IDbContextFactory<EcnanibDbContext> contexts,
    IEnumerable<IClosedTrades> sources,
    ICatalogModels models,
    ExperienceSettings settings,
    TimeProvider clock) : IRoleStrengths
{
    /// <summary>The roles that are measured by their calls.</summary>
    internal static readonly Role[] Analysts = [Role.MarketAnalyst, Role.SentimentAnalyst];

    /// <summary>The roles that are measured by plans: the ones that were executed, and for the Risk Manager the ones that it vetoed.</summary>
    internal static readonly Role[] Traders = [Role.Strategist, Role.RiskManager];

    public Task<RoleStrengthView> OfUserAsync(Guid userId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(filter);

        return SlicesAsync(userId, modelId: null, filter, mode, cancellationToken);
    }

    public Task<RoleStrengthView> OfModelAsync(
        Guid userId, Guid modelId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(filter);

        // The page of a model says every role.
        return SlicesAsync(userId, modelId, filter with { Role = null }, mode, cancellationToken);
    }

    public async Task<IReadOnlyList<ModelStrength>> OfRoleAsync(
        Guid userId, Role role, Market? market, Timeframe? timeframe, TradingMode mode, CancellationToken cancellationToken)
    {
        // Every sample counts, however old, as for a recommendation.
        var read = await ReadAsync(
            userId, modelId: null, new TrackRecordFilter(role, market, timeframe, Mode: null, TrackPeriod.AllTime), mode, cancellationToken);

        // Pooled from the raw numbers of the slices that the choice leaves, and never from
        // their measures. With a market and a timeframe chosen, that is one slice.
        return StrengthRows.Pooled(read.Samples.ByModel(), await models.ByIdAsync(cancellationToken), settings);
    }

    private async Task<RoleStrengthView> SlicesAsync(
        Guid userId, Guid? modelId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken)
    {
        var read = await ReadAsync(userId, modelId, filter, mode, cancellationToken);

        // A model says its provider, and its name. A model of the catalog is never deleted
        // (FR-CAT-5), so the one that held a role is found there for good.
        return new RoleStrengthView(
            mode,
            settings.MinSamples,
            settings.Damping,
            StrengthRows.Slices(read.Samples.BySlice(), await models.ByIdAsync(cancellationToken), settings),
            read.CallsAwaiting,
            read.CallsWithoutCandles,
            read.ShadowTradesOpen,
            read.ShadowTradesWithoutResult);
    }

    /// <summary>
    /// Reads the samples of one user in one mode that a filter counts, as raw numbers by slice,
    /// with how many are left out. A slice and a pooled row are both worked out from what this
    /// answers, so both are of the same numbers.
    /// </summary>
    private async Task<Read> ReadAsync(
        Guid userId, Guid? modelId, TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken)
    {
        var from = filter.Period.Start(clock.GetUtcNow());
        var samples = new StrengthSamples();
        var (callsAwaiting, callsWithoutCandles, tradesOpen, tradesWithoutResult) = (0, 0, 0, 0);

        bool Asked(Role role) => filter.Role is null || filter.Role == role;

        if (Traders.Any(Asked))
        {
            // The closed trades of the mode with a result in R: what a plan that was executed
            // produced, for the model that made it and for the model that approved it.
            foreach (var trade in await sources.OfUserAsync(userId, from, cancellationToken))
            {
                if (trade.Mode != mode || trade.Result?.ResultInR is not { } resultInR || !CountedTrades.Matches(trade, filter))
                {
                    continue;
                }

                foreach (var held in trade.Roles)
                {
                    if (Traders.Contains(held.Role) && Asked(held.Role) && (modelId is null || held.ModelId == modelId))
                    {
                        samples.AddExecuted(new StrengthSlice(held.ModelId, held.Role, trade.Market, trade.Timeframe), userId, resultInR);
                    }
                }
            }
        }

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The reads agree with each other: a row that is scored meanwhile is counted once.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        if (Analysts.Any(Asked))
        {
            var calls = context.Set<AnalystCall>().AsNoTracking().OwnedBy(userId).Where(call => call.Mode == mode);

            if (from is { } start)
            {
                calls = calls.Where(call => call.ClosedAt >= start);
            }

            if (filter.Role is { } role)
            {
                calls = calls.Where(call => call.Role == role);
            }

            if (filter.Market is { } market)
            {
                calls = calls.Where(call => call.Market == market);
            }

            if (filter.Timeframe is { } timeframe)
            {
                calls = calls.Where(call => call.Timeframe == timeframe);
            }

            if (modelId is { } model)
            {
                calls = calls.Where(call => call.ModelId == model);
            }

            // An agent of a short timeframe makes a call every quarter hour, so the calls
            // are counted by the database, and not handed over one by one.
            var counted = await calls
                .GroupBy(call => new { call.ModelId, call.Role, call.Market, call.Timeframe, call.Outcome })
                .Select(slice => new { slice.Key, Calls = slice.Count() })
                .ToListAsync(cancellationToken);

            callsAwaiting = counted.Where(slice => slice.Key.Outcome is null).Sum(slice => slice.Calls);
            callsWithoutCandles = counted.Where(slice => slice.Key.Outcome == CallOutcome.NoCandles).Sum(slice => slice.Calls);

            foreach (var slice in counted.Where(slice => slice.Key.Outcome is CallOutcome.Matched or CallOutcome.Missed))
            {
                samples.AddCalls(
                    new StrengthSlice(slice.Key.ModelId, slice.Key.Role, slice.Key.Market, slice.Key.Timeframe),
                    userId,
                    matched: slice.Key.Outcome == CallOutcome.Matched ? slice.Calls : 0,
                    missed: slice.Key.Outcome == CallOutcome.Missed ? slice.Calls : 0);
            }
        }

        if (Asked(Role.RiskManager))
        {
            var trades = context.Set<ShadowTrade>().AsNoTracking().OwnedBy(userId).Where(trade => trade.Mode == mode);

            if (from is { } start)
            {
                trades = trades.Where(trade => trade.ClosedAt >= start);
            }

            if (filter.Market is { } market)
            {
                trades = trades.Where(trade => trade.Market == market);
            }

            if (filter.Timeframe is { } timeframe)
            {
                trades = trades.Where(trade => trade.Timeframe == timeframe);
            }

            if (modelId is { } model)
            {
                trades = trades.Where(trade => trade.ModelId == model);
            }

            // A veto is rare beside a call, so the shadow trades are handed over as they are:
            // in the order of their closes, so that the same rows always add up in the same way.
            var shadows = await trades
                .OrderBy(trade => trade.ClosedAt)
                .ThenBy(trade => trade.CycleId)
                .Select(trade => new { trade.ModelId, trade.Market, trade.Timeframe, trade.Outcome, trade.ResultInR })
                .ToListAsync(cancellationToken);

            tradesOpen = shadows.Count(trade => trade.Outcome is null);
            tradesWithoutResult = shadows.Count(trade => trade.Outcome is not null && trade.ResultInR is null);

            foreach (var trade in shadows)
            {
                if (trade.ResultInR is { } resultInR)
                {
                    samples.AddVetoed(new StrengthSlice(trade.ModelId, Role.RiskManager, trade.Market, trade.Timeframe), userId, resultInR);
                }
            }
        }

        return new Read(samples, callsAwaiting, callsWithoutCandles, tradesOpen, tradesWithoutResult);
    }

    /// <summary>What was read for one answer: the samples, and how many were left out, each by why.</summary>
    private sealed record Read(
        StrengthSamples Samples, int CallsAwaiting, int CallsWithoutCandles, int ShadowTradesOpen, int ShadowTradesWithoutResult);
}
