using Ecnanib.Catalog;
using Ecnanib.Platform.Settings;
using Ecnanib.Shared;

namespace Ecnanib.Experience;

/// <summary>What a sample counts for: one model in one role, on one market and one timeframe.</summary>
internal readonly record struct StrengthSlice(Guid ModelId, Role Role, Market Market, Timeframe Timeframe);

/// <summary>
/// The raw numbers that the measure of one model in one role is worked out from (FR-EXP-3): how
/// many calls of an analyst matched and how many did not, the result in R of each plan that was
/// executed, and the result in R of the shadow trade of each plan that was vetoed. See "Pooled
/// over markets and timeframes" in docs/experience.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>A measure is worked out from these, and never from other measures.</b> The measure of the
/// Risk Manager is the difference of two means, and the mean of two such differences is not the
/// difference of the means of everything: so what is added up over two slices is the numbers
/// below, and the measure is worked out of the sum.
/// </para>
/// <para>
/// It counts whose samples they are, for the platform-wide board, which says a score only where
/// enough users contribute to it (FR-EXP-10). The count is the one thing that is kept of a user.
/// </para>
/// </remarks>
/// <param name="role">The role that the numbers are of.</param>
internal sealed class RoleTally(Role role)
{
    private readonly List<decimal> _executed = [];
    private readonly List<decimal> _vetoed = [];
    private readonly HashSet<Guid> _contributors = [];

    /// <summary>The role that the numbers are of, which says how its measure is worked out.</summary>
    public Role Role { get; } = role;

    /// <summary>How many calls of an analyst matched the price change.</summary>
    public int Matched { get; private set; }

    /// <summary>How many did not.</summary>
    public int Missed { get; private set; }

    /// <summary>
    /// The result in R of each plan that was executed: for the Strategist the plans that it
    /// made, and for the Risk Manager the plans that it approved.
    /// </summary>
    public IReadOnlyList<decimal> Executed => _executed;

    /// <summary>The result in R of the shadow trade of each plan that the Risk Manager vetoed.</summary>
    public IReadOnlyList<decimal> Vetoed => _vetoed;

    /// <summary>How many users a sample of these is of: each once, however many of the samples are theirs.</summary>
    public int Contributors => _contributors.Count;

    /// <summary>The measure of the role, from these numbers (FR-EXP-3).</summary>
    public RoleMeasure Measure => Role switch
    {
        Role.MarketAnalyst or Role.SentimentAnalyst => RoleMeasures.OfAnalyst(Matched, Missed),
        Role.Strategist => RoleMeasures.OfStrategist(_executed),
        Role.RiskManager => RoleMeasures.OfRiskManager(_executed, _vetoed),
        _ => throw new InvalidOperationException($"The role {Role} has no measure."),
    };

    /// <summary>Counts scored calls of an analyst.</summary>
    public void AddCalls(Guid userId, int matched, int missed)
    {
        if (matched + (long)missed == 0)
        {
            return;
        }

        Matched = checked(Matched + matched);
        Missed = checked(Missed + missed);
        _contributors.Add(userId);
    }

    /// <summary>Counts a plan that was executed, by the result in R of the trade that it opened.</summary>
    public void AddExecuted(Guid userId, decimal resultInR)
    {
        _executed.Add(resultInR);
        _contributors.Add(userId);
    }

    /// <summary>Counts a plan that was vetoed, by the result in R of its shadow trade.</summary>
    public void AddVetoed(Guid userId, decimal resultInR)
    {
        _vetoed.Add(resultInR);
        _contributors.Add(userId);
    }

    /// <summary>Adds the numbers of another tally of the same role to these: the counts, every result, and whose they are.</summary>
    public void Add(RoleTally other)
    {
        if (other.Role != Role)
        {
            throw new ArgumentException("Only the numbers of one role are added up.", nameof(other));
        }

        Matched = checked(Matched + other.Matched);
        Missed = checked(Missed + other.Missed);
        _executed.AddRange(other._executed);
        _vetoed.AddRange(other._vetoed);
        _contributors.UnionWith(other._contributors);
    }
}

/// <summary>
/// The samples that strength scores are worked out from, as they were read: the raw numbers of
/// each slice. A slice and a row that is pooled over several slices both come from here, so both
/// are of the same numbers (FR-EXP-3, FR-EXP-4).
/// </summary>
internal sealed class StrengthSamples
{
    private readonly Dictionary<StrengthSlice, RoleTally> _slices = [];

    /// <summary>Counts the scored calls of an analyst in a slice, of one user.</summary>
    public void AddCalls(StrengthSlice slice, Guid userId, int matched, int missed) => Of(slice).AddCalls(userId, matched, missed);

    /// <summary>Counts a plan that was executed in a slice, of one user: of the Strategist that made it, or of the Risk Manager that approved it.</summary>
    public void AddExecuted(StrengthSlice slice, Guid userId, decimal resultInR) => Of(slice).AddExecuted(userId, resultInR);

    /// <summary>Counts a plan that the Risk Manager of a slice vetoed, of one user.</summary>
    public void AddVetoed(StrengthSlice slice, Guid userId, decimal resultInR) => Of(slice).AddVetoed(userId, resultInR);

    /// <summary>The numbers of each slice: one model in one role, on one market and one timeframe.</summary>
    public IEnumerable<KeyValuePair<StrengthSlice, RoleTally>> BySlice() => _slices;

    /// <summary>
    /// The numbers of each model in each role, added up over every market and timeframe that
    /// was read: the raw numbers of its slices, and not their measures. The slices are added in
    /// the order of the markets and the timeframes, so the same samples give the same sum.
    /// </summary>
    public IEnumerable<KeyValuePair<(Guid ModelId, Role Role), RoleTally>> ByModel()
    {
        var pooled = new Dictionary<(Guid ModelId, Role Role), RoleTally>();

        foreach (var (slice, tally) in _slices.OrderBy(slice => slice.Key.Market).ThenBy(slice => slice.Key.Timeframe))
        {
            var key = (slice.ModelId, slice.Role);

            if (!pooled.TryGetValue(key, out var sum))
            {
                pooled[key] = sum = new RoleTally(slice.Role);
            }

            sum.Add(tally);
        }

        return pooled;
    }

    private RoleTally Of(StrengthSlice slice)
    {
        if (!_slices.TryGetValue(slice, out var tally))
        {
            _slices[slice] = tally = new RoleTally(slice.Role);
        }

        return tally;
    }
}

/// <summary>
/// Makes the rows that are answered from the raw numbers: the measure, whether its sample is
/// enough, and the score, with the model as the catalog has it. It is a rule only: it reads
/// nothing. The rows of a user and those of the platform-wide board are made here alike.
/// </summary>
internal static class StrengthRows
{
    /// <summary>
    /// The slices that have a sample, by provider, by identifier, and then by role, market, and
    /// timeframe. Never by score: nothing is ranked.
    /// </summary>
    public static IReadOnlyList<RoleStrength> Slices(
        IEnumerable<KeyValuePair<StrengthSlice, RoleTally>> tallies,
        IReadOnlyDictionary<Guid, CatalogModel> catalog,
        ExperienceSettings settings) =>
        [
            .. tallies
                .Select(slice => (Slice: slice.Key, Measure: slice.Value.Measure))
                .Where(slice => slice.Measure.Samples > 0 && catalog.ContainsKey(slice.Slice.ModelId))
                .Select(slice => RoleStrength.Of(
                    catalog[slice.Slice.ModelId],
                    slice.Slice.Role,
                    slice.Slice.Market,
                    slice.Slice.Timeframe,
                    slice.Measure,
                    settings.MinSamples,
                    settings.Damping))
                .OrderBy(slice => slice.Model.Provider.Value, StringComparer.Ordinal)
                .ThenBy(slice => slice.Model.Identifier, StringComparer.Ordinal)
                .ThenBy(slice => slice.Role)
                .ThenBy(slice => slice.Market)
                .ThenBy(slice => slice.Timeframe),
        ];

    /// <summary>
    /// The pooled rows that have a sample, one for a model in a role, by provider, by
    /// identifier, and then by role. Never by score: nothing is ranked.
    /// </summary>
    public static IReadOnlyList<ModelStrength> Pooled(
        IEnumerable<KeyValuePair<(Guid ModelId, Role Role), RoleTally>> tallies,
        IReadOnlyDictionary<Guid, CatalogModel> catalog,
        ExperienceSettings settings) =>
        [
            .. tallies
                .Select(row => (row.Key.ModelId, row.Key.Role, Measure: row.Value.Measure))
                .Where(row => row.Measure.Samples > 0 && catalog.ContainsKey(row.ModelId))
                .Select(row => ModelStrength.Of(catalog[row.ModelId], row.Role, row.Measure, settings.MinSamples, settings.Damping))
                .OrderBy(row => row.Model.Provider.Value, StringComparer.Ordinal)
                .ThenBy(row => row.Model.Identifier, StringComparer.Ordinal)
                .ThenBy(row => row.Role),
        ];
}
