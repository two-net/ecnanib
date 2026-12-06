using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Persistence;
using Ecnanib.Shared;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// The open position of an agent, for the page of the agent: positions update in the UI without
/// a manual refresh (FR-NTF-2). And the symbols that the agents of a user hold, for the
/// dashboard, which follows their prices (FR-RPT-1). See "The position on a page" in
/// docs/orders.md.
/// </summary>
/// <remarks>
/// <para>
/// It is asked for the user that a page hands over, which is the one who is signed in: the
/// Decision Engine may not use Accounts. The position of an agent of another user is not found.
/// </para>
/// <para>
/// It only reads the records, and asks the exchange nothing: what a position is worth now is
/// worked out by whoever asks, from a price that is followed. See <see cref="PositionValues"/>.
/// What it says of the margin of a position is what was last read of it, with when that was:
/// see <see cref="PositionDetail"/>.
/// </para>
/// </remarks>
public interface IOpenPositions
{
    /// <summary>
    /// The open position of an agent of a user, with what else the records say of it
    /// (<see cref="OpenPosition.Detail"/>), or null when the agent holds none.
    /// </summary>
    /// <param name="userId">The user whose agent it is.</param>
    /// <param name="agentId">The agent.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<OpenPosition?> OfAgentAsync(Guid userId, Guid agentId, CancellationToken cancellationToken);

    /// <summary>
    /// The symbols that the agents of a user hold a position in, each once, with its market and
    /// its mode: what a page of every agent of the user follows the prices of, so that the
    /// positions can be valued (FR-RPT-1). It says nothing else of the positions.
    /// </summary>
    /// <param name="userId">The user whose agents they are.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    Task<IReadOnlyList<HeldSymbol>> HeldByUserAsync(Guid userId, CancellationToken cancellationToken);
}

/// <summary>A symbol that an agent of a user holds a position in.</summary>
/// <param name="Market">The market that the position is on.</param>
/// <param name="Mode">The mode that the position was opened in.</param>
/// <param name="Symbol">The symbol.</param>
public sealed record HeldSymbol(Market Market, TradingMode Mode, string Symbol);

/// <summary>The open position of an agent, as a page says it.</summary>
/// <param name="Market">The market that it is on.</param>
/// <param name="Mode">The mode that it was opened in, which is that of its agent.</param>
/// <param name="Symbol">Its symbol.</param>
/// <param name="QuoteAsset">The asset that its symbol is priced in, which what it makes is in.</param>
/// <param name="Side">Long or short.</param>
/// <param name="Quantity">How much of the asset it holds.</param>
/// <param name="EntryPrice">The average price that it was entered at.</param>
/// <param name="StopLoss">The price of its stop-loss, when an order for it rests on the exchange, and null when none does: the price alone protects nothing.</param>
/// <param name="TakeProfit">The price of its take-profit, when an order for it rests on the exchange.</param>
/// <param name="OpenedAt">When it was opened.</param>
/// <param name="Detail">
/// What else the records say of it, for the screen of its agent: its value, its fees and its
/// funding so far, what was risked on it, and its margin as it was last read. Null where it was
/// not read: what reads the positions of every agent of a user at once, for the dashboard and
/// the lists, says each without it.
/// </param>
public sealed record OpenPosition(
    Market Market,
    TradingMode Mode,
    string Symbol,
    string QuoteAsset,
    PositionSide Side,
    decimal Quantity,
    decimal EntryPrice,
    decimal? StopLoss,
    decimal? TakeProfit,
    DateTimeOffset OpenedAt,
    PositionDetail? Detail = null)
{
    /// <summary>
    /// What the position would make at a price, before fees and funding, in the asset that its
    /// symbol is priced in: above zero for a profit, below it for a loss.
    /// </summary>
    public decimal UnrealizedAt(decimal price) => PositionValues.Unrealized(Side, EntryPrice, Quantity, price);
}

/// <summary>
/// What the records say of an open position beside what it holds, for the screen of its agent
/// (FR-RPT-2): what it was worth as it was entered, the fees of its entry and its funding so
/// far, what was risked on it, and, on the Futures market, its leverage and the price that the
/// exchange liquidates it at (FR-BIN-F5). See "The position on a page" in docs/orders.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>Everything is as it is stored, and nothing of the exchange is asked for it.</b> The price
/// that the position is liquidated at is the one that the exchange said when the margin of the
/// position was last read, which is every few minutes, and it says when that was: a page never
/// waits for the exchange, and says the age of what it shows.
/// </para>
/// <para>
/// <b>The fees and the funding are what the exchange said</b> (FR-BIN-10), added up by the rule
/// that the equity of its agent and the result of the position are worked out with: see
/// <see cref="ResultSums"/>.
/// </para>
/// <para>
/// <b>R is the R of its result:</b> what the entry says was risked, by the rule that the result
/// of the position is recorded with once it is closed. The stop-loss of a position is moved, and
/// what it holds grows less as it is closed in parts, so neither is taken from the position.
/// </para>
/// </remarks>
/// <param name="Value">
/// What it holds, times the price that it was entered at: what the position was worth as it was
/// entered, in the asset that its symbol is priced in.
/// </param>
/// <param name="EntryFees">
/// The fees of the executions of its entry, each by what it is worth in that asset: a sum of
/// costs, above zero. A fee that has no value is not in the sum.
/// </param>
/// <param name="FeesValued">
/// Whether the fees of its entry are all known: the executions of the entry are stored, and
/// each says what its fee is worth. The executions of an entry of the Futures market are stored
/// within a minute of it.
/// </param>
/// <param name="Funding">
/// What it received as funding so far, less what it paid, as far as that is read: above zero
/// when it received more. Nothing for a position of the Spot market, which has no funding.
/// </param>
/// <param name="RiskAtEntry">
/// R, the amount that was risked as it was opened: the distance from the average price of its
/// entry to the stop-loss that the Risk Guard accepted with it, times what was executed of the
/// entry. Null where the entry does not say all three.
/// </param>
/// <param name="FirstStopLoss">
/// The price of the stop-loss that the Risk Guard accepted with its entry, which R is counted
/// from. Null where no entry of the agent is stored for it.
/// </param>
/// <param name="StopMoved">Whether its stop-loss is at another price now than its first: a plan of its team moved it since.</param>
/// <param name="Leverage">
/// The leverage that the service set for its symbol before the entry (FR-BIN-F2). Null on the
/// Spot market, which has none, and for a position that was opened before the service kept it.
/// </param>
/// <param name="Margin">
/// Its initial margin: its value, divided by its leverage. Null where the leverage is. It is
/// not what the exchange holds for the position now: margin that its user added or took away
/// at the exchange is not in it.
/// </param>
/// <param name="LiquidationPrice">
/// The mark price at which the exchange liquidates it, as the exchange said it at
/// <paramref name="MarginReadAt"/>. Null while its margin was never read, and where the exchange
/// named none then: a position without leverage may have none.
/// </param>
/// <param name="MarginReadAt">
/// When the margin of the position was last read from the exchange: how old
/// <paramref name="LiquidationPrice"/> is. Null while it was never read, as on the Spot market.
/// </param>
public sealed record PositionDetail(
    decimal Value,
    decimal EntryFees,
    bool FeesValued,
    decimal Funding,
    decimal? RiskAtEntry,
    decimal? FirstStopLoss,
    bool StopMoved,
    int? Leverage,
    decimal? Margin,
    decimal? LiquidationPrice,
    DateTimeOffset? MarginReadAt)
{
    /// <summary>
    /// What the position would make at a price, after the fees of its entry and with its funding
    /// so far, in the asset that its symbol is priced in: above zero for a profit, below it for a
    /// loss. The fee of the order that closes it is not in it: it is not paid yet.
    /// </summary>
    /// <param name="position">The position that this is the detail of.</param>
    /// <param name="price">The price that it is valued at: see <see cref="PositionValues.PriceOf"/>.</param>
    /// <exception cref="OverflowException">The numbers are beyond what can be worked out with.</exception>
    public decimal NetUnrealizedAt(OpenPosition position, decimal price)
    {
        ArgumentNullException.ThrowIfNull(position);

        return position.UnrealizedAt(price) - EntryFees + Funding;
    }

    /// <summary>
    /// What the position would make at a price as a multiple of R, the amount that was risked
    /// as it was opened: <see cref="NetUnrealizedAt"/> over <see cref="RiskAtEntry"/>, as the
    /// result of a closed position is said in R. Null where R is not known, or is nothing, and
    /// where the numbers are beyond what can be worked out with.
    /// </summary>
    /// <param name="position">The position that this is the detail of.</param>
    /// <param name="price">The price that it is valued at.</param>
    public decimal? InRAt(OpenPosition position, decimal price)
    {
        ArgumentNullException.ThrowIfNull(position);

        if (RiskAtEntry is not > 0m)
        {
            return null;
        }

        try
        {
            return AgentResults.Rounded(NetUnrealizedAt(position, price) / RiskAtEntry.Value);
        }
        catch (OverflowException)
        {
            // Numbers that cannot be worked out with are no numbers of a market: nothing is said.
            return null;
        }
    }
}

/// <summary>
/// The one rule for what an open position is worth: which price it is valued at, and what it
/// would make at a price. The equity of an agent is worked out with it, and so is what a page
/// says of a position (FR-RSK-5, FR-RSK-8). See "The equity of an agent" in docs/orders.md.
/// </summary>
public static class PositionValues
{
    /// <summary>
    /// The price that a position of a market is valued at: the mark price on the Futures market,
    /// which is what the exchange values the position at and triggers its stop-loss on
    /// (FR-BIN-F3), and the price that the symbol last traded at on the Spot market.
    /// </summary>
    public static ExchangePriceKind PriceOf(Market market) =>
        market == Market.Futures ? ExchangePriceKind.Mark : ExchangePriceKind.LastTraded;

    /// <summary>What a position would make at a price: how far the price is from the price that it was entered at, in its direction, times what it holds.</summary>
    public static decimal Unrealized(PositionSide side, decimal entryPrice, decimal quantity, decimal price) =>
        (side == PositionSide.Long ? price - entryPrice : entryPrice - price) * quantity;
}

/// <summary>
/// The orders of an agent that rest on the exchange, as what an agent holds says them, and the
/// protection of its position among them. The stop-loss of a position is said when an order for
/// it rests, and not otherwise, and so is its take-profit: for a cycle, and for a page.
/// </summary>
internal static class RestingOrders
{
    /// <summary>The orders of an agent that rest on the exchange with a price: an entry that has not filled, a stop-loss, and a take-profit.</summary>
    public static async Task<IReadOnlyList<Order>> OfAsync(EcnanibDbContext context, Guid agentId, CancellationToken cancellationToken) =>
    [
        .. (await StoredOrders.LiveOrdersAsync(context, agentId, cancellationToken))
            .Where(order => OrderStatuses.IsResting(order.Status) && order.Purpose != OrderPurpose.Close && order.Price is not null),
    ];

    /// <summary>The stop-loss and the take-profit of a position among the orders that rest, each null when none rests for it.</summary>
    public static (Order? StopLoss, Order? TakeProfit) Protecting(IReadOnlyList<Order> resting, Position? position) =>
    (
        resting.FirstOrDefault(order => order.Purpose == OrderPurpose.StopLoss && order.PositionId == position?.Id),
        resting.FirstOrDefault(order => order.Purpose == OrderPurpose.TakeProfit && order.PositionId == position?.Id)
    );
}

/// <summary>Reads the open position of an agent from the rows that the Decision Engine keeps. See <see cref="IOpenPositions"/>.</summary>
internal sealed class OpenPositions(IDbContextFactory<EcnanibDbContext> contexts) : IOpenPositions
{
    public async Task<OpenPosition?> OfAgentAsync(Guid userId, Guid agentId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // The position and its orders as they were at one moment: a stop-loss that is executed
        // writes its order and its position at once.
        await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);

        // Asked for by owner: the position of an agent of another user is not found.
        var position = await context.Set<Position>()
            .AsNoTracking()
            .OwnedBy(userId)
            .SingleOrDefaultAsync(held => held.AgentId == agentId && held.ClosedAt == null, cancellationToken);

        if (position is null)
        {
            return null;
        }

        return Of(
            position,
            await RestingOrders.OfAsync(context, agentId, cancellationToken),
            await DetailAsync(context, position, cancellationToken));
    }

    public async Task<IReadOnlyList<HeldSymbol>> HeldByUserAsync(Guid userId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: what the agents of another user hold is not found. A user has
        // few open positions, which the index of their positions by when they were closed holds.
        var held = await context.Set<Position>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Where(position => position.ClosedAt == null)
            .Select(position => new { position.Market, position.Mode, position.Symbol })
            .Distinct()
            .ToListAsync(cancellationToken);

        return
        [
            .. held
                .OrderBy(symbol => symbol.Mode)
                .ThenBy(symbol => symbol.Market)
                .ThenBy(symbol => symbol.Symbol, StringComparer.Ordinal)
                .Select(symbol => new HeldSymbol(symbol.Market, symbol.Mode, symbol.Symbol)),
        ];
    }

    /// <summary>
    /// An open position as a page says it, with its protection among the orders of its agent
    /// that rest on the exchange: the price of its stop-loss, and that of its take-profit, each
    /// when an order rests for it. The page of an agent and the dashboard say it by this rule.
    /// </summary>
    /// <param name="position">The position, as it is stored.</param>
    /// <param name="resting">The orders of its agent that rest on the exchange: see <see cref="RestingOrders.OfAsync"/>.</param>
    /// <param name="detail">What else the records say of it, where that was read: see <see cref="DetailAsync"/>.</param>
    public static OpenPosition Of(Position position, IReadOnlyList<Order> resting, PositionDetail? detail = null)
    {
        ArgumentNullException.ThrowIfNull(position);
        ArgumentNullException.ThrowIfNull(resting);

        var (stopLoss, takeProfit) = RestingOrders.Protecting(resting, position);

        return new OpenPosition(
            position.Market,
            position.Mode,
            position.Symbol,
            position.QuoteAsset,
            position.Side,
            position.Quantity,
            position.EntryPrice,
            stopLoss?.Price,
            takeProfit?.Price,
            position.OpenedAt,
            detail);
    }

    /// <summary>
    /// What else the records say of an open position, for the screen of its agent: see
    /// <see cref="PositionDetail"/>. Null where it is beyond what can be worked out with.
    /// </summary>
    /// <remarks>
    /// It reads with the context that it is given, in the snapshot that the context holds, so
    /// what it says agrees with the position and its orders as they were read. The orders, their
    /// executions, and the funding are asked for by the owner of the position, which was found
    /// by owner itself.
    /// </remarks>
    /// <param name="context">The context, which holds a snapshot.</param>
    /// <param name="position">The position, as it is stored: one that was asked for by owner.</param>
    /// <param name="cancellationToken">Cancels the reads.</param>
    public static async Task<PositionDetail?> DetailAsync(EcnanibDbContext context, Position position, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(context);
        ArgumentNullException.ThrowIfNull(position);

        var id = position.Id;
        var owner = position.UserId;

        // The entry of the position: a position has one. It keeps what was risked, and its
        // executions say the fees that the position has cost so far.
        var entries = context.Set<Order>()
            .AsNoTracking()
            .OwnedBy(owner)
            .Where(order => order.PositionId == id && order.Purpose == OrderPurpose.Entry);

        var entry = await entries
            .OrderBy(order => order.Id)
            .Select(order => new { order.AveragePrice, order.StopLoss, order.ExecutedQuantity, order.FillsRecorded })
            .FirstOrDefaultAsync(cancellationToken);

        // By the one rule for fees and for funding, which the equity of the agent and the
        // result of the position are worked out with (FR-BIN-10).
        var (fees, valued) = await ResultSums.FeesAsync(context, entries, cancellationToken);

        var funding = await ResultSums.FundingAsync(
            context, context.Set<Position>().AsNoTracking().OwnedBy(owner).Where(held => held.Id == id), cancellationToken);

        try
        {
            var value = AgentResults.Rounded(position.Quantity * position.EntryPrice);

            return new PositionDetail(
                value,
                fees,

                // The executions of an entry are stored with it on the Spot market, and when the
                // orders of the agent are next settled on the Futures market: until then its
                // fees are not known, and are not said as nothing.
                FeesValued: valued && entry is { FillsRecorded: true },
                funding,
                entry is null ? null : PositionResults.RiskOf(entry.AveragePrice, entry.StopLoss, entry.ExecutedQuantity),
                entry?.StopLoss,
                StopMoved: entry?.StopLoss is { } first && position.StopLoss != first,
                position.Leverage,
                position.Leverage is { } leverage && leverage > 0 ? AgentResults.Rounded(value / leverage) : null,
                position.LiquidationPrice,
                position.MarginReadAt);
        }
        catch (OverflowException)
        {
            // Numbers that cannot be worked out with are no numbers of a market: the position
            // is said without them.
            return null;
        }
    }
}
