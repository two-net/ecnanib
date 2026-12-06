using Ecnanib.Agents;
using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Persistence;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// The candles of an agent as its screen draws them: the newest closed candles of its symbol and
/// timeframe, each with the indicators that the system computes for its team (FR-RPT-2,
/// FR-CYC-2). See "The indicators" in docs/cycles.md and "Market streams" in docs/exchange.md.
/// </summary>
/// <remarks>
/// <para>
/// It is asked for the user that a page hands over, which is the one who is signed in: the
/// Decision Engine may not use Accounts. The chart of an agent of another user is not found.
/// </para>
/// <para>
/// The candles are the shared ones of the market data, of the market and the environment that
/// the agent trades in (FR-BIN-3): the read that the cycles of the symbol and timeframe make as
/// well, so a chart that many pages show costs one read, and none while what was read still
/// counts. Nothing of it is stored (NFR-DAT-6).
/// </para>
/// </remarks>
public interface IAgentCharts
{
    /// <summary>
    /// The chart of an agent of a user, or null when the user has no such agent. A chart whose
    /// candles the exchange did not give says how the read ended, and has no candle.
    /// </summary>
    /// <param name="userId">The user whose agent it is.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<AgentChart?> OfAgentAsync(Guid userId, Guid agentId, CancellationToken cancellationToken);
}

/// <summary>The candles of an agent, as its screen draws them.</summary>
/// <param name="Market">The market of the agent.</param>
/// <param name="Mode">The mode of the agent, which is the environment that the candles are of.</param>
/// <param name="Symbol">The symbol of the agent.</param>
/// <param name="Timeframe">The timeframe of the agent, which is the length of a candle.</param>
/// <param name="Outcome">How reading the candles ended.</param>
/// <param name="Candles">
/// The newest closed candles, oldest first, <see cref="Shown"/> of them at the most, each with
/// its indicators, when the read succeeded, and nothing otherwise. The candle in progress is not
/// among them: see <see cref="With"/>.
/// </param>
/// <param name="ReadAt">When the read that they are of was sent, by the clock of the service. It is there when the read succeeded.</param>
/// <remarks>
/// <para>
/// <b>The indicators of the newest closed candle are those that the team is told.</b> They are
/// computed by <see cref="Indicators"/>, with the rule of the data package: from every closed
/// candle that the exchange gave, through the candle that they are of, and not only from those
/// that are shown. A cycle that starts at the close of that candle hands its team the same
/// numbers, from the same read.
/// </para>
/// <para>
/// An older candle has the indicators of the candles of this read through it, which are fewer
/// than its own cycle had: its averages can differ from what its team was told in a late digit.
/// An indicator that has too few candles is null, and never a number that stands for one.
/// </para>
/// </remarks>
public sealed record AgentChart(
    Market Market,
    TradingMode Mode,
    string Symbol,
    Timeframe Timeframe,
    ExchangeCallOutcome Outcome,
    IReadOnlyList<ChartCandle> Candles,
    DateTimeOffset? ReadAt)
{
    /// <summary>How many closed candles a chart shows at the most.</summary>
    public const int Shown = 72;

    // The closes of every closed candle that was read, oldest first: what the indicators of
    // the candle in progress are computed from.
    private IReadOnlyList<decimal> Closes { get; init; } = [];

    /// <summary>How many closed candles the indicators of the newest closed candle were computed from: every one that the exchange gave.</summary>
    public int ComputedFrom => Closes.Count;

    /// <summary>The chart of what a read of the closed candles of an agent gave.</summary>
    /// <param name="market">The market of the agent.</param>
    /// <param name="mode">The mode of the agent.</param>
    /// <param name="symbol">The symbol of the agent.</param>
    /// <param name="timeframe">The timeframe of the agent.</param>
    /// <param name="read">The closed candles of the symbol and timeframe, as the market data gave them.</param>
    public static AgentChart Of(Market market, TradingMode mode, string symbol, Timeframe timeframe, ExchangeCandles read)
    {
        ArgumentNullException.ThrowIfNull(read);

        if (read.Outcome != ExchangeCallOutcome.Succeeded)
        {
            return new AgentChart(market, mode, symbol, timeframe, read.Outcome, [], null);
        }

        var closed = read.Candles;
        decimal[] closes = [.. closed.Select(candle => candle.Close)];
        var shown = new List<ChartCandle>(Math.Min(Shown, closed.Count));

        for (var index = Math.Max(0, closed.Count - Shown); index < closed.Count; index++)
        {
            // Every candle that was read, through this one.
            shown.Add(At(closed[index], new ArraySegment<decimal>(closes, 0, index + 1), isClosed: true));
        }

        return new AgentChart(market, mode, symbol, timeframe, read.Outcome, shown, read.ReadAt) { Closes = closes };
    }

    /// <summary>
    /// The candle in progress as a point of the chart, with its indicators as they stand now:
    /// computed by the same rule, from every closed candle that was read and the candle in
    /// progress after them. They move with its price until it closes.
    /// </summary>
    /// <param name="inProgress">The candle in progress, as the market watch says it: see <see cref="SymbolBoard.InProgress"/>.</param>
    /// <returns>
    /// The point, or null when the candle does not begin where the newest closed candle of the
    /// chart ended: a candle has closed since the chart was read, or the exchange has not given
    /// it yet, and the chart is to be read again before anything is drawn after it. It is null
    /// as well for a chart whose read did not succeed.
    /// </returns>
    public ChartCandle? With(ExchangeCandle inProgress)
    {
        ArgumentNullException.ThrowIfNull(inProgress);

        if (Outcome != ExchangeCallOutcome.Succeeded || (Candles.Count > 0 && inProgress.OpenedAt != Candles[^1].Candle.ClosedAt))
        {
            return null;
        }

        return At(inProgress, [.. Closes, inProgress.Close], isClosed: false);
    }

    /// <summary>A candle with the indicators of the closes through it, each with the period that its name says.</summary>
    private static ChartCandle At(ExchangeCandle candle, IReadOnlyList<decimal> through, bool isClosed) =>
        new(
            candle,
            Indicators.ExponentialAverage(through, Indicators.ShortAverage),
            Indicators.ExponentialAverage(through, Indicators.MediumAverage),
            Indicators.RelativeStrength(through, Indicators.RelativeStrengthPeriod),
            isClosed);
}

/// <summary>One candle of a chart, with its indicators.</summary>
/// <param name="Candle">The candle.</param>
/// <param name="Ema20">The exponential moving average of the close at this candle, with a period of 20, or null when there are too few candles for it.</param>
/// <param name="Ema50">The exponential moving average of the close at this candle, with a period of 50, or null when there are too few candles for it.</param>
/// <param name="Rsi14">The relative strength index of the close at this candle, with a period of 14, from 0 to 100, or null when there are too few candles for it.</param>
/// <param name="Closed">Whether the candle is closed. The candle in progress is not, and its figures move until it is.</param>
public sealed record ChartCandle(ExchangeCandle Candle, decimal? Ema20, decimal? Ema50, decimal? Rsi14, bool Closed = true);

/// <summary>Reads the chart of an agent from the shared candles of the market data. See <see cref="IAgentCharts"/>.</summary>
internal sealed class AgentCharts(IDbContextFactory<EcnanibDbContext> contexts, IExchangeMarketData market) : IAgentCharts
{
    public async Task<AgentChart?> OfAgentAsync(Guid userId, Guid agentId, CancellationToken cancellationToken)
    {
        Agent? agent;

        // The row alone, and the connection to the database is let go of before the exchange is asked.
        await using (var context = await contexts.CreateDbContextAsync(cancellationToken))
        {
            // Asked for by owner: an agent of another user is not found, and neither is its chart.
            agent = await context.Set<Agent>()
                .AsNoTracking()
                .OwnedBy(userId)
                .SingleOrDefaultAsync(stored => stored.Id == agentId, cancellationToken);
        }

        if (agent is null)
        {
            return null;
        }

        ExchangeCandles candles;

        try
        {
            candles = await market.GetCandlesAsync(
                agent.Market, agent.Mode, agent.Symbol, CandleIntervals.Of(agent.Timeframe), cancellationToken);
        }
        catch (ArgumentException)
        {
            // An agent keeps its symbol, also when the configuration file no longer lists it:
            // the market data serves no candles of it, and its chart has none.
            candles = new ExchangeCandles(ExchangeCallOutcome.Failed, [], null);
        }

        return AgentChart.Of(agent.Market, agent.Mode, agent.Symbol, agent.Timeframe, candles);
    }
}
