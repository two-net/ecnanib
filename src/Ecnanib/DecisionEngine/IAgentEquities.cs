using Ecnanib.Agents;
using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Persistence;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// The equity of each agent of a user, with what the agent made in the UTC day and what it
/// holds, for the dashboard: total equity across agents, profit and loss for the day, and open
/// positions, per mode (FR-RPT-1). And each agent as a list says it: with how its closed trades
/// came out, and how its equity went of late. See docs/dashboard.md, and "The equity of an
/// agent" in docs/orders.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is the equity that the loss limits are held to, by the same rule:</b> the capital that
/// its user allocated to the agent, plus its net profit or loss to date, with what its open
/// position would make now. <see cref="AgentResults"/> works the result out from the rows, and
/// <see cref="EquityMarks.At"/> says the result as the UTC day began, and the peak. So what it
/// says that an agent has used of its loss limits is what halts the agent (FR-RSK-8): see
/// <see cref="LossLimitUse"/>.
/// </para>
/// <para>
/// <b>It asks the exchange nothing.</b> An open position is valued at the price that the watch
/// has, which is one that a page follows: see <see cref="IExchangePriceWatch.Latest"/>. Where
/// the watch has none, the equity of the agent is not known, and is said as that, and never as
/// a number: a page never waits for the exchange, and never guesses.
/// </para>
/// <para>
/// <b>It is of the mode that each agent is in, in the asset that its symbol is priced in.</b>
/// What an agent did in Demo is never combined with what it does in Live (FR-BIN-11).
/// </para>
/// <para>
/// <b>The agents of a user are read at one moment,</b> in one snapshot: a stop-loss that is
/// executed between two reads is in all of the answer, or in none of it.
/// </para>
/// <para>
/// It is asked for the user that a page hands over, which is the one who is signed in: the
/// Decision Engine may not use Accounts. It only reads, and writes no mark and no equity: that
/// is for what watches the loss limits. See <see cref="LossLimitWatch"/>.
/// </para>
/// </remarks>
public interface IAgentEquities
{
    /// <summary>The equity of each agent of a user, oldest agent first.</summary>
    /// <param name="userId">The user whose agents they are.</param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    Task<IReadOnlyList<AgentEquity>> OfUserAsync(Guid userId, CancellationToken cancellationToken);

    /// <summary>
    /// Each agent of a user as a list says it, oldest agent first: its equity as
    /// <see cref="OfUserAsync"/> says it, how many trades it closed and won in the mode that it is
    /// in, and the newest recordings of its equity (FR-RPT-1). Everything is read at one moment,
    /// in one snapshot, and by owner.
    /// </summary>
    /// <param name="userId">The user whose agents they are.</param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    Task<IReadOnlyList<AgentSummary>> SummariesOfUserAsync(Guid userId, CancellationToken cancellationToken);
}

/// <summary>The equity of an agent at a moment, with what it holds.</summary>
/// <param name="AgentId">The agent.</param>
/// <param name="Mode">The mode that the agent is in, which the figures are of.</param>
/// <param name="Asset">The asset that the symbol of the agent is priced in, which the figures are in.</param>
/// <param name="Capital">The capital that its user allocated to the agent.</param>
/// <param name="Equity">
/// Its equity: the capital, plus its net profit or loss to date, with unrealized profit and loss.
/// Null where it is not known: the price of its open position is not known, or an order that
/// closed a part of a position says no price that it was executed at yet.
/// </param>
/// <param name="MadeToday">
/// What the agent made in the UTC day: its equity now, less its equity as the day began, which
/// is the first that was worked out in the day. Null where its equity is not known.
/// </param>
/// <param name="Position">Its open position, with the protection that rests on the exchange for it, or null when it holds none.</param>
/// <param name="Price">The price that the open position is valued at, as the watch last read it, or null when it holds none, or no price is known.</param>
/// <param name="Limits">
/// How much of its loss limits the agent has used at this equity (FR-RSK-8), or null where its
/// equity is not known, and where a loss cannot be counted: see <see cref="LossLimitUse"/>.
/// </param>
public sealed record AgentEquity(
    Guid AgentId,
    TradingMode Mode,
    string Asset,
    decimal Capital,
    decimal? Equity,
    decimal? MadeToday,
    OpenPosition? Position,
    WatchedPrice? Price,
    LossLimitUse? Limits = null)
{
    /// <summary>What the open position would make at its price, before fees and funding, or null when the agent holds none, or no price is known.</summary>
    public decimal? Unrealized => Position is { } position && Price is { } price ? position.UnrealizedAt(price.Price) : null;
}

/// <summary>
/// How much of its loss limits an agent has used (FR-RSK-4, FR-RSK-8): what it has lost in the
/// UTC day, and how far its equity is below its peak, each beside its limit. See "The loss
/// limits" in docs/risk-guard.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is counted by what halts the agent.</b> <see cref="EquityMarks.At"/> says what the two
/// losses are counted from, as what watches the loss limits would write it now, and
/// <see cref="LossLimits"/> says what was lost of it: the watch asks the same two. So a limit
/// that is used up here is a limit that is reached there, at the same equity, and the next
/// evaluation of the agent halts it. No rule of a page draws it. See <see cref="LossLimitWatch"/>.
/// </para>
/// <para>
/// <b>It is of an equity that is known.</b> Where the price of the open position is not known
/// there is none of it, as nothing is halted on such an equity. And a loss that is counted from
/// nothing is not known: see <see cref="LossLimits.IsKnown"/>.
/// </para>
/// <para>
/// <b>It is of the moment that it was read at.</b> The watch evaluates at every cycle and every
/// reconciliation, and writes what the losses are counted from then. What is read in between
/// says the same marks as the watch would write now, and writes none.
/// </para>
/// </remarks>
/// <param name="DayStartEquity">The equity of the agent as the UTC day began, which its loss of the day is counted from.</param>
/// <param name="PeakEquity">
/// The highest that its equity has been, since it began or since its drawdown limit last halted
/// it, which its drawdown is counted from.
/// </param>
/// <param name="DailyLossPercent">What it has lost in the UTC day, in percent of its equity as the day began. An agent that has gained has lost nothing.</param>
/// <param name="DailyLimitPercent">Its daily loss limit, in percent of its equity as the day began.</param>
/// <param name="DrawdownPercent">How far its equity is below its peak, in percent of the peak.</param>
/// <param name="DrawdownLimitPercent">Its drawdown limit, in percent of its peak equity.</param>
public sealed record LossLimitUse(
    decimal DayStartEquity,
    decimal PeakEquity,
    decimal DailyLossPercent,
    decimal DailyLimitPercent,
    decimal DrawdownPercent,
    decimal DrawdownLimitPercent)
{
    /// <summary>
    /// How much of the daily loss limit is used, from 0 for nothing to 1 for all of it. At 1 the
    /// limit is reached: the agent is halted until the next UTC day, with its next evaluation.
    /// </summary>
    public decimal DailyUsed => Used(DailyLossPercent, DailyLimitPercent);

    /// <summary>
    /// How much of the drawdown limit is used, from 0 for nothing to 1 for all of it. At 1 the
    /// limit is reached: the agent is halted until its user resumes it, with its next evaluation.
    /// </summary>
    public decimal DrawdownUsed => Used(DrawdownPercent, DrawdownLimitPercent);

    /// <summary>
    /// How much of its loss limits an agent has used at an equity, from what the watch counts
    /// its losses from, or null where that is not known: a loss is counted from an equity that is
    /// not above zero, or the numbers are beyond what can be worked out with.
    /// </summary>
    /// <param name="equity">The equity of the agent now, with unrealized profit and loss.</param>
    /// <param name="equityAtDayStart">Its equity as the UTC day began.</param>
    /// <param name="peakEquity">The highest that its equity has been.</param>
    /// <param name="dailyLimitPercent">Its daily loss limit, in percent of its equity as the day began.</param>
    /// <param name="drawdownLimitPercent">Its drawdown limit, in percent of its peak equity.</param>
    public static LossLimitUse? Of(
        decimal equity, decimal equityAtDayStart, decimal peakEquity, decimal dailyLimitPercent, decimal drawdownLimitPercent)
    {
        // A loss that is counted from nothing is not known, and no agent is halted for it.
        if (!LossLimits.IsKnown(equityAtDayStart) || !LossLimits.IsKnown(peakEquity))
        {
            return null;
        }

        try
        {
            return new LossLimitUse(
                equityAtDayStart,
                peakEquity,
                LossLimits.LossPercent(equity, equityAtDayStart),
                dailyLimitPercent,
                LossLimits.LossPercent(equity, peakEquity),
                drawdownLimitPercent);
        }
        catch (OverflowException)
        {
            // Numbers that cannot be worked out with are no numbers of a market: nothing is
            // halted on them, and nothing is said of them.
            return null;
        }
    }

    /// <summary>
    /// The share of a limit that a loss is: all of it once the loss has come to the limit, as
    /// <see cref="LossLimits.IsReached"/> says that a limit is reached at the limit, and never
    /// more than all of it. A limit of nothing is used up by any equity.
    /// </summary>
    private static decimal Used(decimal lossPercent, decimal limitPercent) =>
        limitPercent <= 0m || lossPercent >= limitPercent ? 1m : Math.Max(lossPercent, 0m) / limitPercent;
}

/// <summary>
/// An agent of a user as a list says it (FR-RPT-1): its equity, how its closed trades came out,
/// and how its equity went of late. See <see cref="IAgentEquities.SummariesOfUserAsync"/>.
/// </summary>
/// <remarks>
/// <b>The trades are those of the mode that the agent is in,</b> as its figures are on its own
/// screen: what an agent did in Demo is never combined with what it does in Live (FR-BIN-11). A
/// win is a win of a track record, by the one rule of the experience screens (FR-EXP-2): see
/// <see cref="Experience.TrackRecord.Of"/>.
/// </remarks>
/// <param name="Equity">Its equity now, with what it holds, by the rule of the dashboard.</param>
/// <param name="Closed">How many positions it closed in the mode that it is in.</param>
/// <param name="Counted">
/// How many of them a track record counts: those with a result in R. A position has its result
/// some minutes after it is closed, and one whose entry does not say what was risked has none
/// in R.
/// </param>
/// <param name="Won">How many of the counted trades made more than nothing. A trade of exactly 0 R is no win.</param>
/// <param name="Trend">
/// The newest recordings of its equity in the mode that it is in and the asset that its symbol
/// is priced in, oldest first: <see cref="TrendPoints"/> at the most, and none for an agent whose
/// equity was never recorded.
/// </param>
public sealed record AgentSummary(AgentEquity Equity, int Closed, int Counted, int Won, IReadOnlyList<EquityPoint> Trend)
{
    /// <summary>How many recordings of the equity of an agent a list draws at the most.</summary>
    public const int TrendPoints = 28;

    /// <summary>
    /// The wins among the counted trades, as a fraction from 0 to 1, or null for an agent with
    /// none: the win rate of its track record, as its own screen says it.
    /// </summary>
    public decimal? WinRate => Counted == 0 ? null : (decimal)Won / Counted;
}

/// <summary>What the agents of one mode add up to, in one asset.</summary>
/// <param name="Mode">The mode.</param>
/// <param name="Asset">The asset that the amounts are in.</param>
/// <param name="Agents">How many agents are counted.</param>
/// <param name="Capital">The capital that their user allocated to them.</param>
/// <param name="Equity">Their equity, or null when the equity of one of them is not known.</param>
/// <param name="MadeToday">What they made in the UTC day, or null when that of one of them is not known.</param>
/// <param name="PricedAt">When the oldest of the prices that their open positions are valued at was read, or null when none of them is valued at a price.</param>
public sealed record EquityTotal(
    TradingMode Mode, string Asset, int Agents, decimal Capital, decimal? Equity, decimal? MadeToday, DateTimeOffset? PricedAt);

/// <summary>
/// The one rule for what the equities of agents add up to (FR-RPT-1): each mode on its own, and
/// each asset on its own.
/// </summary>
/// <remarks>
/// <para>
/// <b>Demo and Live are never added up</b> (FR-BIN-11), and neither are two assets: an amount
/// in one is no amount in the other. So a total is of one mode and one asset.
/// </para>
/// <para>
/// <b>A total that has a part which is not known is not known.</b> It is not the sum of the
/// parts that are: that would be a number which is wrong, and looks right.
/// </para>
/// </remarks>
public static class EquityTotals
{
    /// <summary>What the equities add up to, for each mode and asset that an agent is of, by the mode and then by the name of the asset.</summary>
    public static IReadOnlyList<EquityTotal> Of(IEnumerable<AgentEquity> equities)
    {
        ArgumentNullException.ThrowIfNull(equities);

        return
        [
            .. equities
                .GroupBy(equity => (equity.Mode, equity.Asset))
                .OrderBy(group => group.Key.Mode)
                .ThenBy(group => group.Key.Asset, StringComparer.Ordinal)
                .Select(group => new EquityTotal(
                    group.Key.Mode,
                    group.Key.Asset,
                    group.Count(),
                    group.Sum(equity => equity.Capital),
                    group.All(equity => equity.Equity is not null) ? group.Sum(equity => equity.Equity!.Value) : null,
                    group.All(equity => equity.MadeToday is not null) ? group.Sum(equity => equity.MadeToday!.Value) : null,
                    group.Where(equity => equity.Price is not null).Select(equity => (DateTimeOffset?)equity.Price!.ReadAt).Min())),
        ];
    }
}

/// <summary>Works out the equity of each agent of a user from the rows, and the prices that are followed. See <see cref="IAgentEquities"/>.</summary>
internal sealed class AgentEquities(IDbContextFactory<EcnanibDbContext> contexts, IExchangePriceWatch prices, TimeProvider clock)
    : IAgentEquities
{
    public async Task<IReadOnlyList<AgentEquity>> OfUserAsync(Guid userId, CancellationToken cancellationToken)
    {
        IReadOnlyList<(Agent Agent, AgentRows Rows, OpenPosition? Position)> read;

        await using (var context = await contexts.CreateDbContextAsync(cancellationToken))
        await using (await context.BeginSnapshotAsync(cancellationToken))
        {
            read = await ReadAsync(context, userId, cancellationToken);
        }

        var now = clock.GetUtcNow();

        return [.. read.Select(one => Valued(one.Agent, one.Rows, one.Position, prices, now))];
    }

    public async Task<IReadOnlyList<AgentSummary>> SummariesOfUserAsync(Guid userId, CancellationToken cancellationToken)
    {
        IReadOnlyList<(Agent Agent, AgentRows Rows, OpenPosition? Position)> read;
        var trades = new Dictionary<(Guid AgentId, TradingMode Mode), (int Closed, int Counted, int Won)>();
        var trends = new Dictionary<Guid, IReadOnlyList<EquityPoint>>();

        await using (var context = await contexts.CreateDbContextAsync(cancellationToken))
        await using (await context.BeginSnapshotAsync(cancellationToken))
        {
            read = await ReadAsync(context, userId, cancellationToken);

            var results = context.Set<PositionResult>().AsNoTracking().OwnedBy(userId);

            // The closed positions of the user, counted for each agent in each mode by one
            // statement: how many there are, how many have a result in R, and how many of those
            // made more than nothing, which is the win of a track record (FR-EXP-2). The index
            // of the positions of a user by when they were closed finds them.
            var counted = await (
                from position in context.Set<Position>().AsNoTracking().OwnedBy(userId)
                where position.ClosedAt != null
                join result in results on position.Id equals result.PositionId into written
                from result in written.DefaultIfEmpty()
                group (decimal?)result.ResultInR by new { position.AgentId, position.Mode } into closed
                select new
                {
                    closed.Key.AgentId,
                    closed.Key.Mode,
                    Closed = closed.Count(),
                    Counted = closed.Count(inR => inR != null),
                    Won = closed.Count(inR => inR > 0m),
                }).ToListAsync(cancellationToken);

            foreach (var count in counted)
            {
                trades[(count.AgentId, count.Mode)] = (count.Closed, count.Counted, count.Won);
            }

            foreach (var (agent, _, _) in read)
            {
                var id = agent.Id;
                var mode = agent.Mode;
                var asset = agent.QuoteAsset;

                // The newest recordings of the equity of the agent, in its mode and its asset:
                // the index of the key gives them from the newest back.
                var newest = await context.Set<EquitySnapshot>()
                    .AsNoTracking()
                    .OwnedBy(userId)
                    .Where(row => row.AgentId == id && row.Mode == mode && row.Asset == asset)
                    .OrderByDescending(row => row.At)
                    .Take(AgentSummary.TrendPoints)
                    .Select(row => new EquityPoint(row.At, row.Equity, row.Capital))
                    .ToListAsync(cancellationToken);

                // In the order of time, as a line is drawn.
                newest.Reverse();
                trends[id] = newest;
            }
        }

        var now = clock.GetUtcNow();

        return
        [
            .. read.Select(one =>
            {
                // What the agent did in the mode that it is in, and in no other (FR-BIN-11).
                var (closed, counted, won) = trades.GetValueOrDefault((one.Agent.Id, one.Agent.Mode));

                return new AgentSummary(
                    Valued(one.Agent, one.Rows, one.Position, prices, now), closed, counted, won, trends[one.Agent.Id]);
            }),
        ];
    }

    /// <summary>
    /// What the rows say of each agent of a user, oldest agent first: what is settled of its
    /// result, and its open position as a page says it. It reads with the context that it is
    /// given, in the snapshot that the context holds.
    /// </summary>
    private static async Task<IReadOnlyList<(Agent Agent, AgentRows Rows, OpenPosition? Position)>> ReadAsync(
        EcnanibDbContext context, Guid userId, CancellationToken cancellationToken)
    {
        var read = new List<(Agent Agent, AgentRows Rows, OpenPosition? Position)>();

        // Asked for by owner: the agents of another user are not found, and neither is
        // anything of theirs. A user has few agents, and each is asked about in turn.
        var agents = await context.Set<Agent>()
            .AsNoTracking()
            .OwnedBy(userId)
            .OrderBy(agent => agent.CreatedAt)
            .ThenBy(agent => agent.Id)
            .ToListAsync(cancellationToken);

        foreach (var agent in agents)
        {
            var rows = await AgentResults.RowsAsync(context, agent, cancellationToken);

            // The protection of the position as it rests on the exchange, by the rule of
            // the page of the agent: the price alone protects nothing.
            var position = rows.Open is { } open
                ? OpenPositions.Of(open, await RestingOrders.OfAsync(context, agent.Id, cancellationToken))
                : null;

            read.Add((agent, rows, position));
        }

        return read;
    }

    /// <summary>
    /// The equity of an agent from what its rows say, with its open position valued at the
    /// price that the watch has: the one rule for the dashboard and for the screen of an agent
    /// (FR-RPT-1, FR-RPT-2).
    /// </summary>
    /// <param name="agent">The agent, as it is stored.</param>
    /// <param name="rows">What its rows say of its result: see <see cref="AgentResults.RowsAsync"/>.</param>
    /// <param name="position">Its open position as a page says it, or null when it holds none.</param>
    /// <param name="prices">The watch, which is asked for the price that it has, and for nothing of the exchange.</param>
    /// <param name="now">The moment, which says the UTC day that <see cref="AgentEquity.MadeToday"/> is of.</param>
    public static AgentEquity Valued(Agent agent, AgentRows rows, OpenPosition? position, IExchangePriceWatch prices, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(agent);
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(prices);

        // The price that the watch has, when a page follows it. Nothing is asked of the
        // exchange for it, and a price that nobody follows is no error: it is not known.
        var price = position is null
            ? null
            : prices.Latest(position.Market, position.Mode, position.Symbol, PositionValues.PriceOf(position.Market));

        var result = rows.At(price?.Price);

        if (!result.Valued)
        {
            return new AgentEquity(
                agent.Id, agent.Mode, agent.QuoteAsset, agent.AllocatedCapital, Equity: null, MadeToday: null, position, price);
        }

        // The result as the UTC day began, and the peak, as what watches the loss limits would
        // say them now: the loss limits of the agent are counted from the same.
        var (_, atDayStart, peak) = EquityMarks.At(rows.Marks, result.Net, agent.AllocatedCapital, agent.QuoteAsset, now);

        // The capital as it is now is under the result and under both marks, as the watch
        // has it: what is said of the limits here is what the watch would find at this equity.
        var equity = agent.AllocatedCapital + result.Net;

        return new AgentEquity(
            agent.Id,
            agent.Mode,
            agent.QuoteAsset,
            agent.AllocatedCapital,
            equity,
            result.Net - atDayStart,
            position,
            price,
            LossLimitUse.Of(
                equity,
                agent.AllocatedCapital + atDayStart,
                agent.AllocatedCapital + peak,
                agent.DailyLossPercent,
                agent.DrawdownPercent));
    }
}
