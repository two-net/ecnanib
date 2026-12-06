using Ecnanib.Agents;
using Ecnanib.Platform.Persistence;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// Reads the orders of an agent for its user: those that are not over, those that are, a page at
/// a time, the orders that one cycle placed, and the latest executions (FR-RPT-2, FR-NTF-2). See
/// "The orders of an agent" in docs/orders.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>The list and the executions are of the mode that the agent is in now.</b> An order says the
/// mode that its agent had when it was placed, and keeps saying it: what an agent did in Demo is
/// never listed with what it does in Live (FR-BIN-11). The orders of a cycle are asked for by
/// their cycle, which ran in one mode.
/// </para>
/// <para>
/// It takes the user by id, and not from a request: the Decision Engine may not use Accounts.
/// Whatever serves the request hands over the user who is signed in, and an order of an agent of
/// anyone else is not found (NFR-SEC-3).
/// </para>
/// <para>
/// It only reads the records, and asks the exchange nothing: an order is said as its row is now,
/// which is what the exchange last said of it.
/// </para>
/// </remarks>
public interface IOrderRecords
{
    /// <summary>
    /// The orders of an agent of a user, in the mode that the agent is in: every order that is
    /// not over, and one page of those that are, latest first. Null when that user has no such
    /// agent.
    /// </summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="historyPage">Which page of the orders that are over, from 1. A page after the last holds no order.</param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    Task<AgentOrderList?> OfAgentAsync(Guid userId, Guid agentId, int historyPage, CancellationToken cancellationToken);

    /// <summary>
    /// The orders that one cycle of an agent of a user placed, in the order they were written,
    /// each as it is now: what the record of the cycle says of its orders (FR-CYC-10). It answers
    /// while the cycle still runs as well, which is before the cycle is recorded: an order is
    /// written before it is sent. Empty when the cycle placed none, and when that user has no
    /// such agent or the agent no such cycle.
    /// </summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cycleId">The cycle.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<IReadOnlyList<CycleOrderView>> OfCycleAsync(Guid userId, Guid agentId, Guid cycleId, CancellationToken cancellationToken);

    /// <summary>
    /// The latest executions of the orders of an agent of a user, latest first: those in the
    /// symbol that the agent trades now, on its market and in its mode. The exchange numbers the
    /// trades of a symbol of one market in one environment, so only these are told apart by
    /// <see cref="AgentFill.TradeId"/>, and only these are among the trades of the symbol that
    /// the agent is shown with. Empty when there are none, and when that user has no such agent.
    /// </summary>
    /// <param name="userId">The user who is signed in.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    /// <returns><see cref="AgentFill.Shown"/> executions at the most.</returns>
    Task<IReadOnlyList<AgentFill>> LatestFillsAsync(Guid userId, Guid agentId, CancellationToken cancellationToken);
}

/// <summary>The orders of an agent in the mode that it is in, as a page lists them.</summary>
/// <param name="Open">
/// The orders that are not over, in the order they were written: an order that is being sent,
/// one whose outcome is unknown, and one that is with the exchange. An agent has one of each
/// purpose at the most.
/// </param>
/// <param name="Closed">How many orders of the agent are over, in the mode.</param>
/// <param name="Page">Which page of them it is, from 1.</param>
/// <param name="Pages">How many pages there are: 1 at the least.</param>
/// <param name="History">The orders of the page, latest first.</param>
public sealed record AgentOrderList(
    IReadOnlyList<AgentOrderView> Open, int Closed, int Page, int Pages, IReadOnlyList<AgentOrderView> History)
{
    /// <summary>How many orders a page of the history holds.</summary>
    public const int PageSize = 25;
}

/// <summary>One order of an agent, as its user reads it, and as it is now.</summary>
/// <param name="Id">The id of the order.</param>
/// <param name="CycleId">The cycle that placed it, whose timeline shows it, or null for an order that no cycle placed: its user closed the position, or the service settled it.</param>
/// <param name="PlacedAt">When its row was written, which is before it was sent.</param>
/// <param name="ClientOrderId">The identifier that the order carries at the exchange (FR-BIN-6).</param>
/// <param name="Purpose">What it is for.</param>
/// <param name="Type">The kind of order.</param>
/// <param name="Side">Whether it buys or sells.</param>
/// <param name="Price">The price that a stop is triggered at, or the price of an entry at a price. Null for an order at the market.</param>
/// <param name="Quantity">How much it is for.</param>
/// <param name="ExecutedQuantity">How much of it is executed, as far as the exchange has said.</param>
/// <param name="AveragePrice">The average price of what is executed, or null when nothing is.</param>
/// <param name="ReduceOnly">
/// Whether it was sent as an order that only reduces a position, which is a flag of the Futures
/// market: see <see cref="AgentOrderViews.ReduceOnly"/>. Null for an order of the Spot market,
/// which has no such flag: nothing is to be said of it there, and not that it is off.
/// </param>
/// <param name="Status">What has become of it.</param>
/// <param name="UpdatedAt">When its status last changed.</param>
/// <param name="Market">
/// The market that it was placed on: that of its agent then. An agent that is stopped and holds
/// nothing can be given another market and another symbol (FR-AGT-8), and its orders keep theirs.
/// </param>
/// <param name="Symbol">The symbol that it was placed in: that of its agent then.</param>
public sealed record AgentOrderView(
    Guid Id,
    Guid? CycleId,
    DateTimeOffset PlacedAt,
    string ClientOrderId,
    OrderPurpose Purpose,
    OrderType Type,
    OrderSide Side,
    decimal? Price,
    decimal Quantity,
    decimal ExecutedQuantity,
    decimal? AveragePrice,
    bool? ReduceOnly,
    OrderStatus Status,
    DateTimeOffset UpdatedAt,
    Market Market,
    string Symbol);

/// <summary>One execution of an order of an agent, as the exchange said it.</summary>
/// <param name="TradeId">The number that the exchange gave the execution: the number of the trade, among the trades of its symbol.</param>
/// <param name="Side">Whether the order that was executed bought or sold.</param>
/// <param name="Price">The price that it was executed at.</param>
/// <param name="Quantity">How much of the asset that is traded was executed.</param>
/// <param name="At">When it was executed.</param>
public sealed record AgentFill(string TradeId, OrderSide Side, decimal Price, decimal Quantity, DateTimeOffset At)
{
    /// <summary>How many of the latest executions of an agent are read.</summary>
    public const int Shown = 50;
}

/// <summary>
/// Makes the orders as their user reads them: one rule for an order on the list of its agent, and
/// one for an order of a cycle, which the record of the cycle goes by as well.
/// </summary>
public static class AgentOrderViews
{
    /// <summary>
    /// Whether an order of a purpose on a market was sent as one that only reduces a position.
    /// On the Futures market everything but an entry only closes a position, and is sent so: the
    /// protection of a position is reduce-only (FR-BIN-F3), and so is the order that closes it.
    /// The Spot market has no positions and no such flag: the answer there is null.
    /// </summary>
    /// <param name="market">The market that the order was placed on.</param>
    /// <param name="purpose">What the order is for.</param>
    public static bool? ReduceOnly(Market market, OrderPurpose purpose) =>
        market == Market.Futures ? purpose != OrderPurpose.Entry : null;

    /// <summary>An order as the list of its agent says it.</summary>
    internal static AgentOrderView Of(Order order) => new(
        order.Id,
        order.CycleId,
        order.CreatedAt,
        order.ClientOrderId,
        order.Purpose,
        order.Type,
        order.Side,
        order.Price,
        order.Quantity,
        order.ExecutedQuantity,
        order.AveragePrice,

        // By the market that the order was placed on, which is not that of its agent for good.
        ReduceOnly(order.Market, order.Purpose),
        order.Status,
        order.UpdatedAt,
        order.Market,
        order.Symbol);

    /// <summary>An order as the record of its cycle says it.</summary>
    internal static CycleOrderView OfCycle(Order order) => new(
        order.Purpose,
        order.Type,
        order.Side,
        order.Symbol,
        order.Price,
        order.StopLoss,
        order.TakeProfit,
        order.Quantity,
        order.Status,
        order.ExecutedQuantity,
        order.AveragePrice,
        order.ClientOrderId,
        order.ExchangeOrderId,
        order.CreatedAt,
        order.UpdatedAt);
}

/// <summary>Reads the orders of an agent from the rows that the Decision Engine keeps, for the user that it is asked for.</summary>
internal sealed class OrderRecords(IDbContextFactory<EcnanibDbContext> contexts) : IOrderRecords
{
    public async Task<AgentOrderList?> OfAgentAsync(Guid userId, Guid agentId, int historyPage, CancellationToken cancellationToken)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(historyPage, 1);

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The orders that are not over, the count of those that are, and a page of them are
        // three reads, and an order may be written to between them: they are read as they were
        // at one moment, so that an order is on one of the two lists, and on one only.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        // Asked for by owner: an agent of another user is not found, and neither is anything of it.
        var agent = await context.Set<Agent>()
            .AsNoTracking()
            .OwnedBy(userId)
            .SingleOrDefaultAsync(stored => stored.Id == agentId, cancellationToken);

        if (agent is null)
        {
            return null;
        }

        // In the mode that the agent is in now, and in no other (FR-BIN-11). An order that is
        // not over is of that mode in any case: the mode of an agent is switched only while it
        // holds nothing (FR-AGT-8).
        var mode = agent.Mode;
        var ofAgent = context.Set<Order>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(order => order.AgentId == agentId && order.Mode == mode);

        var open = await ofAgent
            .Where(order => OrderStatuses.Live.Contains(order.Status))
            .OrderBy(order => order.CreatedAt)
            .ThenBy(order => order.Id)
            .ToListAsync(cancellationToken);

        var over = ofAgent.Where(order => !OrderStatuses.Live.Contains(order.Status));

        var closed = await over.CountAsync(cancellationToken);
        var pages = Math.Max((closed + AgentOrderList.PageSize - 1) / AgentOrderList.PageSize, 1);

        // A page after the last holds no order, and is not asked for: the database is asked for
        // no row beyond those that it has.
        var history = historyPage > pages
            ? []
            : await over
                .OrderByDescending(order => order.CreatedAt)
                .ThenByDescending(order => order.Id)
                .Skip((historyPage - 1) * AgentOrderList.PageSize)
                .Take(AgentOrderList.PageSize)
                .ToListAsync(cancellationToken);

        return new AgentOrderList(
            [.. open.Select(AgentOrderViews.Of)],
            closed,
            historyPage,
            pages,
            [.. history.Select(AgentOrderViews.Of)]);
    }

    public async Task<IReadOnlyList<CycleOrderView>> OfCycleAsync(Guid userId, Guid agentId, Guid cycleId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: an order of another user's agent is not found. An order names its
        // cycle by the id alone, and the cycle has no row while it runs, so it is an order of
        // the cycle when it is of the agent that the cycle is asked for as well.
        var orders = await context.Set<Order>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(order => order.AgentId == agentId && order.CycleId == cycleId)
            .OrderBy(order => order.CreatedAt)
            .ThenBy(order => order.Id)
            .ToListAsync(cancellationToken);

        return [.. orders.Select(AgentOrderViews.OfCycle)];
    }

    public async Task<IReadOnlyList<AgentFill>> LatestFillsAsync(Guid userId, Guid agentId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: an agent of another user is not found, and has no executions here.
        var agent = await context.Set<Agent>()
            .AsNoTracking()
            .OwnedBy(userId)
            .SingleOrDefaultAsync(stored => stored.Id == agentId, cancellationToken);

        if (agent is null)
        {
            return [];
        }

        var (mode, market, symbol) = (agent.Mode, agent.Market, agent.Symbol);

        // Both are asked for by owner. An execution names its order, and the order its agent,
        // with the mode, the market, and the symbol that the agent had when it was placed: the
        // executions of what the agent trades now are those whose numbers are of one series.
        var latest = await (
            from fill in context.Set<Fill>().AsNoTracking().OwnedBy(userId)
            join order in context.Set<Order>().AsNoTracking().OwnedBy(userId) on fill.OrderId equals order.Id
            where order.AgentId == agentId && order.Mode == mode && order.Market == market && order.Symbol == symbol
            orderby fill.At descending, fill.Id descending
            select new { fill.TradeId, order.Side, fill.Price, fill.Quantity, fill.At })
            .Take(AgentFill.Shown)
            .ToListAsync(cancellationToken);

        return [.. latest.Select(fill => new AgentFill(fill.TradeId, fill.Side, fill.Price, fill.Quantity, fill.At))];
    }
}
