using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.RiskGuard;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// Positions update in the UI without a manual refresh (FR-NTF-2): the page of an agent says the
/// open position of the agent, which is asked for by owner (NFR-SEC-3), with the protection
/// that rests on the exchange for it. What a position is worth at a price is one rule, which
/// the equity of an agent is worked out with as well. And it says what else the records say of
/// the position, for the screen of the agent (FR-RPT-2): its fees and its funding so far, what
/// was risked on it, and its margin as the exchange last said it (FR-BIN-F5), none of which the
/// exchange is asked for as a page is written. See "The position on a page" in docs/orders.md.
/// </summary>
public class OpenPositionTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    [Fact]
    public async Task The_open_position_of_an_agent_is_said_to_its_user_and_an_agent_that_holds_none_says_none()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.Id, Morning, name: "Holds");
        var held = await application.GiveAgentAsync(ada.Id, Morning, name: "Held");
        var never = await application.GiveAgentAsync(ada.Id, Morning, name: "Never");

        // One agent holds a position, after one that is over. Another held one, which is over.
        await application.GiveTradeAsync(ada.Id, holds, Morning.AddHours(-3));
        await application.GiveTradeAsync(ada.Id, holds, Morning, holdingSeconds: 600, closed: false);
        await application.GiveTradeAsync(ada.Id, held, Morning.AddHours(-1));

        var position = await application.OpenPositions.OfAgentAsync(ada.Id, holds, TestContext.Current.CancellationToken);

        // The position as it is stored: nothing of the exchange is asked for it. What it holds
        // was worth 1000 as it was entered. No entry of the agent is stored for it, so nothing
        // says its fees, or what was risked on it, and a position of Spot has no margin.
        Assert.Equal(
            new OpenPosition(
                Market.Spot,
                TradingMode.Demo,
                "BTCUSDT",
                "USDT",
                PositionSide.Long,
                Quantity: 0.01m,
                EntryPrice: 100_000m,
                StopLoss: null,
                TakeProfit: null,
                OpenedAt: Morning.AddMinutes(-10),
                new PositionDetail(
                    Value: 1000m,
                    EntryFees: 0m,
                    FeesValued: false,
                    Funding: 0m,
                    RiskAtEntry: null,
                    FirstStopLoss: null,
                    StopMoved: false,
                    Leverage: null,
                    Margin: null,
                    LiquidationPrice: null,
                    MarginReadAt: null)),
            position);

        Assert.Null(await application.OpenPositions.OfAgentAsync(ada.Id, held, TestContext.Current.CancellationToken));
        Assert.Null(await application.OpenPositions.OfAgentAsync(ada.Id, never, TestContext.Current.CancellationToken));
        Assert.Null(await application.OpenPositions.OfAgentAsync(ada.Id, Guid.NewGuid(), TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task The_position_of_an_agent_of_another_user_is_not_found()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Morning);
        var ofGrace = await application.GiveAgentAsync(grace.Id, Morning);

        await application.GiveTradeAsync(ada.Id, ofAda, Morning, closed: false);

        // The id of an agent says which position, and never whose: to Grace, the agent of Ada
        // holds nothing, as an agent that does not exist holds nothing.
        Assert.NotNull(await application.OpenPositions.OfAgentAsync(ada.Id, ofAda, TestContext.Current.CancellationToken));
        Assert.Null(await application.OpenPositions.OfAgentAsync(grace.Id, ofAda, TestContext.Current.CancellationToken));
        Assert.Null(await application.OpenPositions.OfAgentAsync(grace.Id, ofGrace, TestContext.Current.CancellationToken));
        Assert.Null(await application.OpenPositions.OfAgentAsync(ada.Id, ofGrace, TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task The_symbols_that_the_agents_of_a_user_hold_are_said_each_once_and_to_that_user_alone()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);

        // Ada has nothing open yet.
        Assert.Empty(await application.OpenPositions.HeldByUserAsync(ada.Id, TestContext.Current.CancellationToken));

        var spot = await application.GiveAgentAsync(ada.Id, Morning, name: "Spot");
        var futures = await application.GiveAgentAsync(ada.Id, Morning, name: "Futures", market: Market.Futures);
        var live = await application.GiveAgentAsync(ada.Id, Morning, name: "Live", mode: TradingMode.Live);
        var ether = await application.GiveAgentAsync(ada.Id, Morning, name: "Ether", symbol: "ETHUSDT", state: AgentState.Stopped);
        var again = await application.GiveAgentAsync(ada.Id, Morning, name: "Again", symbol: "ETHUSDT", state: AgentState.Stopped);
        var held = await application.GiveAgentAsync(ada.Id, Morning, name: "Held", symbol: "SOLUSDT");
        var hers = await application.GiveAgentAsync(grace.Id, Morning, name: "Hers", symbol: "BNBUSDT");

        foreach (var agent in new[] { spot, futures, live, ether, again })
        {
            await application.GiveTradeAsync(ada.Id, agent, Morning, closed: false);
        }

        // A position that is over is held no longer, and one of another user is not Ada's.
        await application.GiveTradeAsync(ada.Id, held, Morning.AddHours(-1));
        await application.GiveTradeAsync(grace.Id, hers, Morning, closed: false);

        // Each symbol once, on its market, in its mode: two agents that hold the same are one
        // price to follow. Nothing else of a position is said.
        Assert.Equal(
            [
                new HeldSymbol(Market.Spot, TradingMode.Demo, "BTCUSDT"),
                new HeldSymbol(Market.Spot, TradingMode.Demo, "ETHUSDT"),
                new HeldSymbol(Market.Futures, TradingMode.Demo, "BTCUSDT"),
                new HeldSymbol(Market.Spot, TradingMode.Live, "BTCUSDT"),
            ],
            await application.OpenPositions.HeldByUserAsync(ada.Id, TestContext.Current.CancellationToken));

        Assert.Equal(
            [new HeldSymbol(Market.Spot, TradingMode.Demo, "BNBUSDT")],
            await application.OpenPositions.HeldByUserAsync(grace.Id, TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task The_protection_of_a_position_is_said_while_an_order_for_it_rests_on_the_exchange_and_not_otherwise()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);
        var position = await application.GiveTradeAsync(ada.Id, agent, Morning, closed: false);

        // The stop-loss rests, and the take-profit is still on its way: the price alone protects nothing.
        var stopLoss = await application.GiveProtectionAsync(ada.Id, agent, position, OrderPurpose.StopLoss, price: 99_000m, Morning);
        var takeProfit = await application.GiveProtectionAsync(ada.Id, agent, position, OrderPurpose.TakeProfit, price: 102_000m, Morning, OrderStatus.Sending);

        var held = await application.OpenPositions.OfAgentAsync(ada.Id, agent, TestContext.Current.CancellationToken);
        Assert.Equal((99_000m, (decimal?)null), (held!.StopLoss, held.TakeProfit));

        // Both rest, one of them executed in part.
        await MoveAsync(application, takeProfit, OrderStatus.PartiallyFilled);

        held = await application.OpenPositions.OfAgentAsync(ada.Id, agent, TestContext.Current.CancellationToken);
        Assert.Equal((99_000m, 102_000m), (held!.StopLoss, held.TakeProfit));

        // An order that the exchange took off no longer rests.
        await MoveAsync(application, stopLoss, OrderStatus.Canceled);

        held = await application.OpenPositions.OfAgentAsync(ada.Id, agent, TestContext.Current.CancellationToken);
        Assert.Equal(((decimal?)null, 102_000m), (held!.StopLoss, held.TakeProfit));
    }

    [Theory]
    [InlineData(PositionSide.Long, 100_000, 0.02, 100_500, 10)]
    [InlineData(PositionSide.Long, 100_000, 0.02, 99_000, -20)]
    [InlineData(PositionSide.Short, 100_000, 0.02, 99_000, 20)]
    [InlineData(PositionSide.Short, 100_000, 0.02, 100_500, -10)]
    [InlineData(PositionSide.Long, 100_000, 0.02, 100_000, 0)]
    public void What_a_position_would_make_at_a_price_is_how_far_the_price_is_from_its_entry_in_its_direction_times_what_it_holds(
        PositionSide side, decimal entryPrice, decimal quantity, decimal price, decimal made)
    {
        Assert.Equal(made, PositionValues.Unrealized(side, entryPrice, quantity, price));

        // A page says it of the position that it shows, by the same rule.
        var position = new OpenPosition(
            Market.Futures, TradingMode.Demo, "BTCUSDT", "USDT", side, quantity, entryPrice, StopLoss: null, TakeProfit: null, Morning);

        Assert.Equal(made, position.UnrealizedAt(price));
    }

    [Fact]
    public void A_position_is_valued_at_the_mark_price_on_futures_and_at_the_price_that_its_symbol_last_traded_at_on_spot()
    {
        Assert.Equal(ExchangePriceKind.Mark, PositionValues.PriceOf(Market.Futures));
        Assert.Equal(ExchangePriceKind.LastTraded, PositionValues.PriceOf(Market.Spot));
    }

    [Fact]
    public async Task A_position_of_Futures_says_what_was_risked_on_it_its_fees_its_funding_and_its_margin_as_it_was_last_read()
    {
        using var application = new OrdersApplication();
        var providers = application.Application.Providers;
        var agent = await application.GiveAgentAsync(market: Market.Futures);
        await application.PlaceAsync(agent, GuardCases.OpenLongOnFutures);

        var opened = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        // 0.02 that was entered at 60000 was worth 1200, at the leverage of 2 that the Risk
        // Guard computed for the order, so its margin was 600. Its stop-loss at 59000 risks 20.
        // The executions of an entry of Futures are stored when the orders of the agent are
        // next settled: until then its fees are not known, and are not said as nothing. And
        // nothing has read its margin yet.
        Assert.Equal(
            new PositionDetail(
                Value: 1200m,
                EntryFees: 0m,
                FeesValued: false,
                Funding: 0m,
                RiskAtEntry: 20m,
                FirstStopLoss: 59000m,
                StopMoved: false,
                Leverage: 2,
                Margin: 600m,
                LiquidationPrice: null,
                MarginReadAt: null),
            opened!.Detail);

        // What settles the orders stores the executions of the entry, with its fee of 1.2. The
        // position paid 0.3 as funding and received 0.1. And what watches the positions reads
        // its margin: Binance liquidates it at 50000.
        await application.SettleAsync(agent.Id);
        await GiveFundingAsync(application, agent, -0.3m, 0.1m);

        application.Clock.Set(application.Clock.GetUtcNow().AddMinutes(4));
        providers.FuturesPosition = _ => HeldPositions.Long(mark: 60500m);
        await application.WatchAsync();

        var readAt = application.Clock.GetUtcNow();
        var asked = providers.FuturesPositionsAsked.Count;

        // A minute later the page says all of it as it is stored, with when the margin was read.
        application.Clock.Set(readAt.AddMinutes(1));

        var held = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        Assert.Equal(
            new PositionDetail(
                Value: 1200m,
                EntryFees: 1.2m,
                FeesValued: true,
                Funding: -0.2m,
                RiskAtEntry: 20m,
                FirstStopLoss: 59000m,
                StopMoved: false,
                Leverage: 2,
                Margin: 600m,
                LiquidationPrice: 50000m,
                MarginReadAt: readAt),
            held!.Detail);

        // The page never waits for Binance: nothing was asked of it for this.
        Assert.Equal(asked, providers.FuturesPositionsAsked.Count);

        // At 60500 the position would make 10 before fees and funding, which is 8.6 after the
        // fee of its entry and with its funding: 0.43 of the 20 that were risked.
        Assert.Equal(
            (10m, 8.6m, 0.43m),
            (held.UnrealizedAt(60500m), held.Detail!.NetUnrealizedAt(held, 60500m), held.Detail.InRAt(held, 60500m)));
    }

    [Fact]
    public async Task A_position_of_Spot_says_the_fee_of_its_entry_at_once_and_has_no_leverage_and_no_margin()
    {
        using var application = new OrdersApplication();
        var agent = await application.GiveAgentAsync();
        await application.PlaceAsync(agent, GuardCases.OpenLong);

        // 0.01 that was bought at 60000 was worth 600, for a fee of 0.6, which is stored with
        // the entry on Spot. Its stop-loss at 59000 risks 10. Spot has no leverage, no margin,
        // no funding, and no price that a position is liquidated at.
        var expected = new PositionDetail(
            Value: 600m,
            EntryFees: 0.6m,
            FeesValued: true,
            Funding: 0m,
            RiskAtEntry: 10m,
            FirstStopLoss: 59000m,
            StopMoved: false,
            Leverage: null,
            Margin: null,
            LiquidationPrice: null,
            MarginReadAt: null);

        var held = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        Assert.Equal(expected, held!.Detail);

        // What watches the positions of Futures reads nothing of it, and writes nothing to it.
        application.Clock.Set(application.Clock.GetUtcNow().AddMinutes(4));
        await application.WatchAsync();

        held = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        Assert.Equal(expected, held!.Detail);
        Assert.Empty(application.Application.Providers.FuturesPositionsAsked);
    }

    [Fact]
    public async Task A_stop_loss_that_was_moved_is_said_as_moved_and_what_was_risked_stays_what_the_entry_says()
    {
        using var application = new OrdersApplication();
        var agent = await application.GiveAgentAsync();
        await application.PlaceAsync(agent, GuardCases.OpenLong);

        var before = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        Assert.Equal((59000m, 59000m, false, 10m), (before!.StopLoss, before.Detail!.FirstStopLoss, before.Detail.StopMoved, before.Detail.RiskAtEntry));

        // A plan of its team moves the stop-loss up to 59800, which reduces its risk.
        await application.PlaceAsync(agent, GuardCases.Adjust);

        var after = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        // The stop-loss that rests is the new one. R is counted from the first, which the entry
        // keeps: what the position would lose at its stop-loss now is less than what was risked.
        Assert.Equal((59800m, 59000m, true, 10m), (after!.StopLoss, after.Detail!.FirstStopLoss, after.Detail.StopMoved, after.Detail.RiskAtEntry));
    }

    [Theory]
    [InlineData(PositionSide.Long, 60500, 8.5, 0.425)]
    [InlineData(PositionSide.Long, 59000, -21.5, -1.075)]
    [InlineData(PositionSide.Short, 59000, 18.5, 0.925)]
    [InlineData(PositionSide.Long, 60000, -1.5, -0.075)]
    public void What_a_position_would_make_after_the_fees_of_its_entry_and_with_its_funding_is_said_as_an_amount_and_in_R(
        PositionSide side, decimal price, decimal net, decimal inR)
    {
        // 0.02 that was entered at 60000, for a fee of 1.2, which paid 0.3 as funding so far,
        // with 20 risked on it.
        var detail = new PositionDetail(
            Value: 1200m,
            EntryFees: 1.2m,
            FeesValued: true,
            Funding: -0.3m,
            RiskAtEntry: 20m,
            FirstStopLoss: side == PositionSide.Long ? 59000m : 61000m,
            StopMoved: false,
            Leverage: 2,
            Margin: 600m,
            LiquidationPrice: null,
            MarginReadAt: null);

        var position = new OpenPosition(
            Market.Futures, TradingMode.Demo, "BTCUSDT", "USDT", side, 0.02m, 60000m, StopLoss: null, TakeProfit: null, Morning, detail);

        Assert.Equal(net, detail.NetUnrealizedAt(position, price));
        Assert.Equal(inR, detail.InRAt(position, price));

        // Where R is not known, or is nothing, the amount is said and no multiple of R is.
        Assert.Null((detail with { RiskAtEntry = null }).InRAt(position, price));
        Assert.Null((detail with { RiskAtEntry = 0m }).InRAt(position, price));
        Assert.Equal(net, (detail with { RiskAtEntry = null }).NetUnrealizedAt(position, price));
    }

    /// <summary>Stores what the open position of an agent received and paid as funding, as what watches the positions stores it.</summary>
    private static async Task GiveFundingAsync(OrdersApplication application, Agent agent, params decimal[] amounts)
    {
        var position = Assert.Single(await application.PositionsOfAsync(agent.Id));

        await using var context = await application.Application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.AddRange(amounts.Select((amount, index) => new Funding(
            Guid.CreateVersion7(),
            position.Id,
            agent.UserId,
            transactionId: $"800{index}",
            amount,
            asset: "USDT",
            application.Clock.GetUtcNow().AddMinutes(index))));

        await context.SaveChangesAsync(TestContext.Current.CancellationToken);
    }

    private static async Task MoveAsync(AccountsApplication application, Guid orderId, OrderStatus status)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        await context.Set<Order>()
            .Where(order => order.Id == orderId)
            .ExecuteUpdateAsync(row => row.SetProperty(order => order.Status, status), TestContext.Current.CancellationToken);
    }
}
