using Ecnanib.Platform.Persistence;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// How many calls of the roles were made of late, and how many of them did not end with a valid
/// result: the error rate of the calls to the models, which an operator status screen shows
/// (FR-OPS-2). See "What is not asked for by owner" in docs/ownership.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is of every user, and names none.</b> It counts the recorded calls of the roles
/// (FR-TEAM-8) across users, and answers with two numbers: no user, no agent, no model, and
/// nothing that a model answered (FR-OPS-5). So it is not asked for by owner, and takes no user.
/// </para>
/// <para>
/// <b>Nothing of it is stored.</b> It is counted from the rows each time it is asked for, so it
/// says what those rows say: the calls of a cycle are recorded when the cycle ends, and the
/// calls of an agent go with the agent when it is deleted.
/// </para>
/// <para>
/// <b>A call is one that was made,</b> by the rule of <see cref="IAiUsage"/>: in a cycle that a
/// close started and in a test cycle alike, in Demo as in Live. A row that says that no call was
/// made, because the user had no key or because the calls were paused, is no call. Where the
/// calls are paused is said by <see cref="ICallPauses"/>.
/// </para>
/// </remarks>
public interface IRoleCallRates
{
    /// <summary>The calls of the roles of every user in the last <see cref="RoleCallRate.Recent"/>, by the clock of the service.</summary>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<RoleCallRate> RecentAsync(CancellationToken cancellationToken);
}

/// <summary>What the calls of the roles of every user came to over a span of time, as numbers.</summary>
/// <param name="Window">How long the span is, which ends at the moment that was asked at.</param>
/// <param name="Calls">How many calls were made in it.</param>
/// <param name="Failed">
/// How many of them did not end with a valid result: the provider gave no answer, or the answer
/// was rejected by the validation (FR-TEAM-6). A call that was made once more and then answered
/// validly is one that failed and one that did not.
/// </param>
public sealed record RoleCallRate(TimeSpan Window, int Calls, int Failed)
{
    /// <summary>How far back the calls are counted: 24 hours.</summary>
    public static readonly TimeSpan Recent = TimeSpan.FromHours(24);

    /// <summary>
    /// The share of the calls that did not end with a valid result, in percent, or null when no
    /// call was made: of no calls, none failed and none did not, and no rate is said.
    /// </summary>
    public decimal? FailedPercent => Calls > 0 ? Failed * 100m / Calls : null;
}

/// <summary>Counts the recorded calls of the roles, of every user. See <see cref="IRoleCallRates"/>.</summary>
internal sealed class RoleCallRates(IDbContextFactory<EcnanibDbContext> contexts, TimeProvider clock) : IRoleCallRates
{
    public async Task<RoleCallRate> RecentAsync(CancellationToken cancellationToken)
    {
        var since = clock.GetUtcNow().Subtract(RoleCallRate.Recent);

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Across users: it is a count of the service, and answers with numbers alone. The index
        // of the calls by when they were made finds those of the span, and the database counts
        // them: no row is handed over, and so nothing that a model answered.
        var counted = await context.Set<RoleOutput>()
            .AsNoTracking()
            .Where(output => output.CalledAt >= since
                && output.Outcome != RoleCallOutcome.NoKey
                && output.Outcome != RoleCallOutcome.ProviderPaused
                && output.Outcome != RoleCallOutcome.KeyPaused)
            .GroupBy(output => output.Validation)
            .Select(slice => new { Validation = slice.Key, Calls = slice.Count() })
            .ToListAsync(cancellationToken);

        return new RoleCallRate(
            RoleCallRate.Recent,
            counted.Sum(slice => slice.Calls),
            counted.Where(slice => slice.Validation != RoleValidation.Valid).Sum(slice => slice.Calls));
    }
}
