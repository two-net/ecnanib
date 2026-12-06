using Ecnanib.Catalog;
using Ecnanib.Platform.Persistence;
using Ecnanib.Platform.Settings;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Experience;

/// <summary>
/// The strength scores of the platform-wide board: the measure and the strength score of each
/// model in each role (FR-EXP-3, FR-EXP-4), from what the agents of every user who has not left
/// the board did, where enough users and samples contribute (FR-EXP-10). See "The strength
/// scores of the board" in docs/experience.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It takes no user, and answers with none.</b> A row is what the calls, the executed plans,
/// and the vetoed plans of many users add up to. Nothing in an answer says a user, an agent, a
/// cycle, a position, a symbol, a balance, or one trade, and a row that too few contribute to is
/// not in the answer at all.
/// </para>
/// <para>
/// <b>It is held to the gates of the board.</b> A row is answered only when at least
/// <c>Experience:Board:MinUsers</c> users and <c>Experience:Board:MinTrades</c> samples of its
/// role's measure contribute to it, by <see cref="BoardSlice.IsShown(int, int, ExperienceBoardSettings)"/>,
/// and a user who left the board, who has a row of <see cref="BoardOptOut"/>, is left out where
/// the samples are read.
/// </para>
/// <para>
/// <b>The measure, the formula, and the minimum sample are those of a user's own scores,</b>
/// worked out from the same raw numbers by the same rules: see <see cref="IRoleStrengths"/>.
/// Demo and Live are never added up (FR-EXP-9, FR-BIN-11): it takes its mode, and chooses none.
/// </para>
/// <para>
/// <b>Nothing of it is stored.</b> It reads the scored calls and the shadow trades of every
/// contributor, which are rows of Experience, and their closed trades through
/// <see cref="IBoardTrades"/>, each time it is asked. It is not asked for by owner: see "What is
/// not asked for by owner" in docs/ownership.md. It only reads.
/// </para>
/// </remarks>
public interface IBoardStrengths
{
    /// <summary>
    /// The slices of every model that enough users and samples contribute to, in one mode: one
    /// model in one role, on one market and one timeframe, each held to the gates by itself. It
    /// is the record of a user's own scores, so that what recommends a team reads either alike.
    /// </summary>
    /// <param name="filter">Which slices are answered, and from how far back their samples are. Its mode is not gone by.</param>
    /// <param name="mode">The mode whose samples count.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns>
    /// The slices that are shown, by provider, by identifier, and then by role, market, and
    /// timeframe. It says nothing of what is left out: the four counts of the view are 0, because
    /// such a number would be of samples that too few may contribute to.
    /// </returns>
    Task<RoleStrengthView> OfEveryoneAsync(TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken);

    /// <summary>
    /// The strength of every model in one role, in one mode, each as one row: pooled over every
    /// market where none is chosen, and over every timeframe where none is, as
    /// <see cref="IRoleStrengths.OfRoleAsync"/> pools the scores of a user. A pooled row is an
    /// extension of the strength score of the specification (FR-EXP-4), and is labelled as one.
    /// </summary>
    /// <param name="role">The role.</param>
    /// <param name="market">The market, or null for every market together.</param>
    /// <param name="timeframe">The timeframe, or null for every timeframe together.</param>
    /// <param name="mode">The mode whose samples count.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns>
    /// One row for each model that enough users and samples contribute to in the role, counted
    /// over everything that the row pools, by provider and then by identifier.
    /// </returns>
    Task<IReadOnlyList<ModelStrength>> OfRoleAsync(
        Role role, Market? market, Timeframe? timeframe, TradingMode mode, CancellationToken cancellationToken);
}

/// <summary>Works out the strength scores of the board from the samples of everyone who contributes.</summary>
internal sealed class BoardStrengths(
    IDbContextFactory<EcnanibDbContext> contexts,
    IEnumerable<IBoardTrades> sources,
    ICatalogModels models,
    ExperienceSettings settings,
    TimeProvider clock) : IBoardStrengths
{
    public async Task<RoleStrengthView> OfEveryoneAsync(TrackRecordFilter filter, TradingMode mode, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(filter);

        var samples = await ReadAsync(
            filter.Role, filter.Market, filter.Timeframe, filter.Period.Start(clock.GetUtcNow()), mode, cancellationToken);

        // A slice is held to the gates by itself: one that too few contribute to is not worked
        // out, and is in no answer. Neither is a number of what is left out.
        return new RoleStrengthView(
            mode,
            settings.MinSamples,
            settings.Damping,
            StrengthRows.Slices(samples.BySlice().Where(slice => Shown(slice.Value)), await models.ByIdAsync(cancellationToken), settings),
            CallsAwaiting: 0,
            CallsWithoutCandles: 0,
            ShadowTradesOpen: 0,
            ShadowTradesWithoutResult: 0);
    }

    public async Task<IReadOnlyList<ModelStrength>> OfRoleAsync(
        Role role, Market? market, Timeframe? timeframe, TradingMode mode, CancellationToken cancellationToken)
    {
        // Every sample counts, however old, as for the pooled rows of a user.
        var samples = await ReadAsync(role, market, timeframe, from: null, mode, cancellationToken);

        // The gates are asked of the pooled row: of the users and the samples of everything
        // that it adds up.
        return StrengthRows.Pooled(samples.ByModel().Where(row => Shown(row.Value)), await models.ByIdAsync(cancellationToken), settings);
    }

    /// <summary>Whether enough users and samples contribute to a row for it to be answered (FR-EXP-10).</summary>
    private bool Shown(RoleTally tally) => BoardSlice.IsShown(tally.Contributors, tally.Measure.Samples, settings.Board);

    /// <summary>
    /// Reads the samples of every contributor in one mode, as raw numbers by slice, each with
    /// whose it is. Only what is a sample is read: a call that is scored, and a plan with a
    /// result in R.
    /// </summary>
    private async Task<StrengthSamples> ReadAsync(
        Role? role, Market? market, Timeframe? timeframe, DateTimeOffset? from, TradingMode mode, CancellationToken cancellationToken)
    {
        var samples = new StrengthSamples();

        bool Asked(Role one) => role is null || role == one;

        if (RoleStrengths.Traders.Any(Asked))
        {
            // The closed trades with a result in R of everyone who has not left the board:
            // whoever keeps the trades leaves the others out.
            foreach (var contributed in await sources.OfContributorsAsync(from, cancellationToken))
            {
                var trade = contributed.Trade;

                if (trade.Mode != mode
                    || trade.Result?.ResultInR is not { } resultInR
                    || (market is not null && trade.Market != market)
                    || (timeframe is not null && trade.Timeframe != timeframe))
                {
                    continue;
                }

                foreach (var held in trade.Roles)
                {
                    if (RoleStrengths.Traders.Contains(held.Role) && Asked(held.Role))
                    {
                        samples.AddExecuted(
                            new StrengthSlice(held.ModelId, held.Role, trade.Market, trade.Timeframe), contributed.UserId, resultInR);
                    }
                }
            }
        }

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The calls and the shadow trades are read as they were at one moment, with who left
        // the board: a user who leaves it while this reads is in both, or in neither.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        // Of every user but those who left the board. This is not asked for by owner: it is the
        // samples of the board, which says what they add up to and nothing of one user. A user
        // who left it is left out here, where the rows are read.
        var left = context.Set<BoardOptOut>();

        if (RoleStrengths.Analysts.Any(Asked))
        {
            var calls = context.Set<AnalystCall>()
                .AsNoTracking()
                .Where(call => call.Mode == mode
                    && (call.Outcome == CallOutcome.Matched || call.Outcome == CallOutcome.Missed)
                    && !left.Any(optOut => optOut.UserId == call.UserId));

            if (from is { } start)
            {
                calls = calls.Where(call => call.ClosedAt >= start);
            }

            if (role is { } asked)
            {
                calls = calls.Where(call => call.Role == asked);
            }

            if (market is { } traded)
            {
                calls = calls.Where(call => call.Market == traded);
            }

            if (timeframe is { } length)
            {
                calls = calls.Where(call => call.Timeframe == length);
            }

            // Counted by the database, by slice, outcome, and user: the user is read to count
            // the users of a row, and is in no answer.
            var counted = await calls
                .GroupBy(call => new { call.UserId, call.ModelId, call.Role, call.Market, call.Timeframe, call.Outcome })
                .Select(slice => new { slice.Key, Calls = slice.Count() })
                .ToListAsync(cancellationToken);

            foreach (var slice in counted)
            {
                samples.AddCalls(
                    new StrengthSlice(slice.Key.ModelId, slice.Key.Role, slice.Key.Market, slice.Key.Timeframe),
                    slice.Key.UserId,
                    matched: slice.Key.Outcome == CallOutcome.Matched ? slice.Calls : 0,
                    missed: slice.Key.Outcome == CallOutcome.Missed ? slice.Calls : 0);
            }
        }

        if (Asked(Role.RiskManager))
        {
            var trades = context.Set<ShadowTrade>()
                .AsNoTracking()
                .Where(trade => trade.Mode == mode
                    && trade.ResultInR != null
                    && !left.Any(optOut => optOut.UserId == trade.UserId));

            if (from is { } start)
            {
                trades = trades.Where(trade => trade.ClosedAt >= start);
            }

            if (market is { } traded)
            {
                trades = trades.Where(trade => trade.Market == traded);
            }

            if (timeframe is { } length)
            {
                trades = trades.Where(trade => trade.Timeframe == length);
            }

            // In the order of their closes, so that the same rows always add up in the same way.
            var shadows = await trades
                .OrderBy(trade => trade.ClosedAt)
                .ThenBy(trade => trade.CycleId)
                .Select(trade => new { trade.UserId, trade.ModelId, trade.Market, trade.Timeframe, trade.ResultInR })
                .ToListAsync(cancellationToken);

            foreach (var trade in shadows)
            {
                samples.AddVetoed(
                    new StrengthSlice(trade.ModelId, Role.RiskManager, trade.Market, trade.Timeframe), trade.UserId, trade.ResultInR!.Value);
            }
        }

        return samples;
    }
}
