using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Persistence;
using Ecnanib.Tests.RiskGuard;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// The orders of an agent as its user reads them: those that are not over, those that are, a
/// page at a time, the orders of one cycle, and the latest executions, in the mode that the
/// agent is in (FR-RPT-2, FR-BIN-11), and to its user alone (NFR-SEC-3). See "The orders of an
/// agent" in docs/orders.md.
/// </summary>
/// <remarks>
/// An order of these tests is a row that the test stores, as the application stores one: it is
/// of the mode, the market, and the symbol that its agent has when it is stored, unless the test
/// says otherwise. An agent is given another mode, market, or symbol by writing its row, which
/// stands for its user changing it while it is stopped and holds nothing.
/// </remarks>
public class OrderRecordsTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 30, 9, 0, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task An_order_that_is_not_over_is_open_and_every_other_order_is_history()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);
        var cycle = Guid.CreateVersion7();

        // An order in each status, a minute apart. An agent has one order of each purpose that
        // is not over at the most, so the four that are not over are of four purposes.
        var statuses = new (OrderStatus Status, OrderPurpose Purpose)[]
        {
            (OrderStatus.Filled, OrderPurpose.Entry),
            (OrderStatus.NotPlaced, OrderPurpose.Entry),
            (OrderStatus.Open, OrderPurpose.StopLoss),
            (OrderStatus.Rejected, OrderPurpose.Entry),
            (OrderStatus.PartiallyFilled, OrderPurpose.TakeProfit),
            (OrderStatus.Canceled, OrderPurpose.Entry),
            (OrderStatus.Sending, OrderPurpose.Entry),
            (OrderStatus.Expired, OrderPurpose.Entry),
            (OrderStatus.Unknown, OrderPurpose.Close),
        };

        var stored = new List<Order>();
        for (var minute = 0; minute < statuses.Length; minute++)
        {
            stored.Add(await GiveOrderAsync(
                application, ada.Id, agent, Morning.AddMinutes(minute), statuses[minute].Status, statuses[minute].Purpose, cycleId: minute == 0 ? cycle : null));
        }

        var list = await application.OrderRecords.OfAgentAsync(ada.Id, agent, historyPage: 1, Cancellation);

        Assert.NotNull(list);

        // The orders that are not over, in the order they were written: those that the table
        // of the statuses says are live, and no others.
        Assert.Equal(
            [OrderStatus.Open, OrderStatus.PartiallyFilled, OrderStatus.Sending, OrderStatus.Unknown],
            list.Open.Select(order => order.Status));
        Assert.All(list.Open, order => Assert.True(OrderStatuses.IsLive(order.Status)));

        // Every other order is over, and is history, the latest first.
        Assert.Equal(
            [OrderStatus.Expired, OrderStatus.Canceled, OrderStatus.Rejected, OrderStatus.NotPlaced, OrderStatus.Filled],
            list.History.Select(order => order.Status));
        Assert.Equal((5, 1, 1), (list.Closed, list.Page, list.Pages));

        // Each status is on one of the two lists, and each order once.
        Assert.Equal(
            Enum.GetValues<OrderStatus>().Order(),
            list.Open.Concat(list.History).Select(order => order.Status).Order());
        Assert.Equal(stored.Select(order => order.Id).Order(), list.Open.Concat(list.History).Select(order => order.Id).Order());

        // An order is said as its row is now: the entry that was executed, which a cycle placed.
        var entry = stored[0];

        Assert.Equal(
            new AgentOrderView(
                entry.Id,
                cycle,
                Morning,
                entry.ClientOrderId,
                OrderPurpose.Entry,
                OrderType.Market,
                OrderSide.Buy,
                Price: null,
                Quantity: 0.01m,
                ExecutedQuantity: 0.01m,
                AveragePrice: 100_000m,
                ReduceOnly: null,
                OrderStatus.Filled,
                Morning.AddSeconds(5),
                Market.Spot,
                "BTCUSDT"),
            list.History[^1]);

        // The stop-loss that rests says the price that it is triggered at, and no cycle: none placed it.
        var stopLoss = list.Open[0];

        Assert.Equal(
            (OrderPurpose.StopLoss, OrderType.Stop, OrderSide.Sell, (decimal?)99_000m, 0m, (decimal?)null, (Guid?)null),
            (stopLoss.Purpose, stopLoss.Type, stopLoss.Side, stopLoss.Price, stopLoss.ExecutedQuantity, stopLoss.AveragePrice, stopLoss.CycleId));

        // And the take-profit of which a part is executed says how much, and at what price.
        Assert.Equal((0.005m, (decimal?)100_000m), (list.Open[1].ExecutedQuantity, list.Open[1].AveragePrice));
    }

    [Fact]
    public async Task An_agent_that_has_placed_nothing_has_no_order_and_one_page_of_none()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        var list = await application.OrderRecords.OfAgentAsync(ada.Id, agent, historyPage: 1, Cancellation);

        Assert.NotNull(list);
        Assert.Empty(list.Open);
        Assert.Empty(list.History);
        Assert.Equal((0, 1, 1), (list.Closed, list.Page, list.Pages));

        Assert.Empty(await application.OrderRecords.LatestFillsAsync(ada.Id, agent, Cancellation));
        Assert.Empty(await application.OrderRecords.OfCycleAsync(ada.Id, agent, Guid.CreateVersion7(), Cancellation));
    }

    [Fact]
    public async Task The_orders_that_are_over_are_read_a_page_at_a_time_latest_first()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        // 27 orders that are over, a minute apart, and one that rests, written between them.
        var over = new List<Guid>();
        for (var minute = 0; minute < 27; minute++)
        {
            over.Add((await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(minute), OrderStatus.Filled)).Id);
        }

        var resting = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(10).AddSeconds(30), OrderStatus.Open, OrderPurpose.StopLoss);

        var orders = application.OrderRecords;
        var first = await orders.OfAgentAsync(ada.Id, agent, historyPage: 1, Cancellation);
        var second = await orders.OfAgentAsync(ada.Id, agent, historyPage: 2, Cancellation);

        Assert.NotNull(first);
        Assert.NotNull(second);
        Assert.Equal((27, 1, 2, AgentOrderList.PageSize), (first.Closed, first.Page, first.Pages, first.History.Count));
        Assert.Equal((27, 2, 2, 2), (second.Closed, second.Page, second.Pages, second.History.Count));

        // The latest first, across the pages, each order once.
        Assert.Equal(Enumerable.Reverse(over), first.History.Concat(second.History).Select(order => order.Id));

        // The order that is not over is on no page of the history, and is said with every page.
        Assert.Equal([resting.Id], first.Open.Select(order => order.Id));
        Assert.Equal([resting.Id], second.Open.Select(order => order.Id));

        // A page after the last holds none, and says how many pages there are, however far after.
        foreach (var page in new[] { 3, int.MaxValue })
        {
            var after = await orders.OfAgentAsync(ada.Id, agent, page, Cancellation);

            Assert.NotNull(after);
            Assert.Equal((27, page, 2), (after.Closed, after.Page, after.Pages));
            Assert.Empty(after.History);
            Assert.Single(after.Open);
        }

        // There is no page before the first.
        await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() => orders.OfAgentAsync(ada.Id, agent, historyPage: 0, Cancellation));
    }

    [Fact]
    public async Task The_orders_and_the_executions_are_those_of_the_mode_that_the_agent_is_in_now()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        // What the agent did in Demo: two orders that are over, one of them executed.
        var demoEntry = await GiveOrderAsync(application, ada.Id, agent, Morning, OrderStatus.Filled);
        var demoCancelled = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(1), OrderStatus.Canceled);
        await GiveFillAsync(application, demoEntry, "9001", Morning);

        // Its user switches it to Live, which an agent that holds nothing can be (FR-AGT-7), and
        // it places an entry there that is executed, and a stop-loss that rests.
        application.Database.Execute($"UPDATE agents SET mode = 'Live' WHERE id = '{agent}'");

        var liveEntry = await GiveOrderAsync(application, ada.Id, agent, Morning.AddHours(1), OrderStatus.Filled);
        var liveStop = await GiveOrderAsync(application, ada.Id, agent, Morning.AddHours(1).AddSeconds(1), OrderStatus.Open, OrderPurpose.StopLoss);
        await GiveFillAsync(application, liveEntry, "9001", Morning.AddHours(1));

        Assert.Equal(
            ["Demo", "Demo", "Live", "Live"],
            application.Database.Column($"SELECT mode FROM orders WHERE agent_id = '{agent}' ORDER BY created_at"));

        // In Live it shows what it did in Live, and nothing of Demo: Demo results are never
        // combined with Live results (FR-BIN-11).
        var inLive = await application.OrderRecords.OfAgentAsync(ada.Id, agent, historyPage: 1, Cancellation);

        Assert.NotNull(inLive);
        Assert.Equal([liveStop.Id], inLive.Open.Select(order => order.Id));
        Assert.Equal([liveEntry.Id], inLive.History.Select(order => order.Id));
        Assert.Equal((1, 1), (inLive.Closed, inLive.Pages));
        Assert.Equal(
            [Morning.AddHours(1)],
            (await application.OrderRecords.LatestFillsAsync(ada.Id, agent, Cancellation)).Select(fill => fill.At));

        // Back in Demo it shows what it did in Demo, as it was, and nothing of Live. The
        // stop-loss of Live is over by then: an agent is switched only while it holds nothing.
        application.Database.Execute($"UPDATE orders SET status = 'Canceled' WHERE id = '{liveStop.Id}'");
        application.Database.Execute($"UPDATE agents SET mode = 'Demo' WHERE id = '{agent}'");

        var inDemo = await application.OrderRecords.OfAgentAsync(ada.Id, agent, historyPage: 1, Cancellation);

        Assert.NotNull(inDemo);
        Assert.Empty(inDemo.Open);
        Assert.Equal([demoCancelled.Id, demoEntry.Id], inDemo.History.Select(order => order.Id));
        Assert.Equal((2, 1), (inDemo.Closed, inDemo.Pages));
        Assert.Equal(
            [Morning],
            (await application.OrderRecords.LatestFillsAsync(ada.Id, agent, Cancellation)).Select(fill => fill.At));
    }

    [Fact]
    public async Task An_order_of_Futures_says_whether_it_only_reduces_and_an_order_of_Spot_says_nothing_of_it()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var onFutures = await application.GiveAgentAsync(ada.Id, Morning, name: "Futures", market: Market.Futures);
        var onSpot = await application.GiveAgentAsync(ada.Id, Morning, name: "Spot", symbol: "SOLUSDT");

        // An order of each purpose for each, all of them over.
        var purposes = Enum.GetValues<OrderPurpose>();
        foreach (var agent in new[] { onFutures, onSpot })
        {
            for (var minute = 0; minute < purposes.Length; minute++)
            {
                await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(minute), OrderStatus.Filled, purposes[minute]);
            }
        }

        // On Futures everything but an entry only closes a position, and was sent as an order
        // that only reduces (FR-BIN-F3): an entry was not.
        var futures = (await application.OrderRecords.OfAgentAsync(ada.Id, onFutures, historyPage: 1, Cancellation))!.History;

        Assert.Equal(
            [
                (OrderPurpose.Entry, (bool?)false),
                (OrderPurpose.StopLoss, true),
                (OrderPurpose.Close, true),
                (OrderPurpose.TakeProfit, true),
            ],
            futures.OrderBy(order => order.PlacedAt).Select(order => (order.Purpose, order.ReduceOnly)));
        Assert.All(futures, order => Assert.Equal(Market.Futures, order.Market));

        // The Spot market has no such flag: nothing is said of it, and not that it is off.
        var spot = (await application.OrderRecords.OfAgentAsync(ada.Id, onSpot, historyPage: 1, Cancellation))!.History;

        Assert.Equal(purposes.Length, spot.Count);
        Assert.All(spot, order => Assert.Equal((Market.Spot, "SOLUSDT", null), (order.Market, order.Symbol, order.ReduceOnly)));

        // The one rule, for every purpose on either market.
        Assert.All(purposes, purpose =>
        {
            Assert.Equal(purpose != OrderPurpose.Entry, AgentOrderViews.ReduceOnly(Market.Futures, purpose));
            Assert.Null(AgentOrderViews.ReduceOnly(Market.Spot, purpose));
        });

        // An order keeps the market and the symbol that it was placed on, and is said by them:
        // its agent is given the Spot market and another symbol, which one that is stopped and
        // holds nothing can be (FR-AGT-8), and its orders of Futures are orders of Futures still.
        application.Database.Execute($"UPDATE agents SET market = 'Spot', symbol = 'ETHUSDT' WHERE id = '{onFutures}'");

        var kept = (await application.OrderRecords.OfAgentAsync(ada.Id, onFutures, historyPage: 1, Cancellation))!.History;

        Assert.Equal(
            futures.Select(order => (order.Id, order.Market, order.Symbol, order.ReduceOnly)),
            kept.Select(order => (order.Id, order.Market, order.Symbol, order.ReduceOnly)));
        Assert.All(kept, order => Assert.Equal((Market.Futures, "BTCUSDT"), (order.Market, order.Symbol)));
    }

    [Fact]
    public async Task What_an_order_of_Futures_says_of_only_reducing_is_what_the_exchange_was_sent()
    {
        using var application = new OrdersApplication();
        var agent = await application.GiveAgentAsync(market: Market.Futures);
        var orders = application.Application.OrderRecords;

        // A plan opens a short position, as a cycle places it: an entry at the market, and the
        // stop-loss and the take-profit that rest for it.
        await application.PlaceAsync(agent, GuardCases.OpenShort);

        var placed = await orders.OfAgentAsync(agent.UserId, agent.Id, historyPage: 1, Cancellation);

        Assert.NotNull(placed);
        Assert.Equal([OrderPurpose.StopLoss, OrderPurpose.TakeProfit], placed.Open.Select(order => order.Purpose).Order());
        Assert.Equal([OrderPurpose.Entry], placed.History.Select(order => order.Purpose));

        // Its user closes the position: the protection is taken off, and an order closes it.
        Assert.Equal(PositionCloseOutcome.Closed, await application.CloseAsync(agent.Id));

        var closed = await orders.OfAgentAsync(agent.UserId, agent.Id, historyPage: 1, Cancellation);

        Assert.NotNull(closed);
        Assert.Empty(closed.Open);
        Assert.Equal(
            [OrderPurpose.Entry, OrderPurpose.StopLoss, OrderPurpose.Close, OrderPurpose.TakeProfit],
            closed.History.Select(order => order.Purpose).Order());

        // The flag is worked out, and not stored: it is held here to what Binance was asked for
        // with each order. Everything but the entry was sent as an order that only reduces.
        Assert.All(closed.History, order =>
        {
            var asked = Assert.Single(application.Binance.Asked, sent => sent.ClientOrderId == order.ClientOrderId);

            Assert.Equal(asked.ReduceOnly, order.ReduceOnly);
            Assert.Equal(order.Purpose != OrderPurpose.Entry, order.ReduceOnly);
        });
    }

    [Fact]
    public async Task The_orders_of_a_cycle_are_read_while_it_runs_and_as_its_record_says_them_once_it_is_recorded()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);
        var other = await application.GiveAgentAsync(ada.Id, Morning, name: "Other", symbol: "SOLUSDT");

        // A cycle that still runs: it has no record yet, and its orders are written already,
        // each before it was sent. An entry that was executed, and the stop-loss that rests.
        var running = Guid.CreateVersion7();
        var entry = await GiveOrderAsync(application, ada.Id, agent, Morning, OrderStatus.Filled, cycleId: running);
        var stopLoss = await GiveOrderAsync(
            application, ada.Id, agent, Morning.AddSeconds(1), OrderStatus.Open, OrderPurpose.StopLoss, cycleId: running);

        // Orders that are not of it: one that no cycle placed, one of another cycle, and one of
        // another agent that names the cycle, which names its cycle by the id alone.
        await GiveOrderAsync(application, ada.Id, agent, Morning.AddSeconds(2), OrderStatus.Canceled);
        await GiveOrderAsync(application, ada.Id, agent, Morning.AddSeconds(3), OrderStatus.Rejected, cycleId: Guid.CreateVersion7());
        await GiveOrderAsync(application, ada.Id, other, Morning.AddSeconds(4), OrderStatus.Rejected, cycleId: running);

        Assert.Null(await application.RecordedCycles.FindAsync(ada.Id, agent, running, Cancellation));

        var whileItRuns = await application.OrderRecords.OfCycleAsync(ada.Id, agent, running, Cancellation);

        // In the order they were written, each as it is now.
        Assert.Equal(
            [
                new CycleOrderView(
                    OrderPurpose.Entry, OrderType.Market, OrderSide.Buy, "BTCUSDT", Price: null, StopLoss: 99_000m, TakeProfit: 102_000m,
                    Quantity: 0.01m, OrderStatus.Filled, ExecutedQuantity: 0.01m, AveragePrice: 100_000m, entry.ClientOrderId,
                    ExchangeOrderId: "7001", Morning, Morning.AddSeconds(5)),
                new CycleOrderView(
                    OrderPurpose.StopLoss, OrderType.Stop, OrderSide.Sell, "BTCUSDT", Price: 99_000m, StopLoss: null, TakeProfit: null,
                    Quantity: 0.01m, OrderStatus.Open, ExecutedQuantity: 0m, AveragePrice: null, stopLoss.ClientOrderId,
                    ExchangeOrderId: "7001", Morning.AddSeconds(1), Morning.AddSeconds(6)),
            ],
            whileItRuns);

        // The stop-loss is executed: the next read says so.
        application.Database.Execute($"UPDATE orders SET status = 'Filled', executed_quantity = 0.01, average_price = 98990 WHERE id = '{stopLoss.Id}'");

        Assert.Equal(
            [OrderStatus.Filled, OrderStatus.Filled],
            (await application.OrderRecords.OfCycleAsync(ada.Id, agent, running, Cancellation)).Select(order => order.Status));

        // A cycle that is recorded: what is read of its orders is what its record says of them
        // (FR-CYC-10), because one rule makes both.
        var recorded = await application.GiveCycleAsync(ada.Id, agent, Morning.AddHours(1));
        var record = await application.RecordedCycles.FindAsync(ada.Id, agent, recorded, Cancellation);

        Assert.NotNull(record);
        Assert.Equal(2, record.Orders.Count);
        Assert.Equal(record.Orders, await application.OrderRecords.OfCycleAsync(ada.Id, agent, recorded, Cancellation));

        // A cycle is asked for with its agent: with another agent of the same user it has no orders.
        Assert.Empty(await application.OrderRecords.OfCycleAsync(ada.Id, other, recorded, Cancellation));
    }

    [Fact]
    public async Task The_latest_executions_of_an_agent_are_read_latest_first_in_the_symbol_that_it_trades_now()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        // A purchase that was executed in 30 parts and a sale in 23, a second apart: 53 in all.
        var bought = await GiveOrderAsync(application, ada.Id, agent, Morning, OrderStatus.Filled);
        var sold = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(1), OrderStatus.Filled, OrderPurpose.StopLoss);

        for (var number = 0; number < 53; number++)
        {
            await GiveFillAsync(
                application,
                number < 30 ? bought : sold,
                tradeId: (9000 + number).ToString(System.Globalization.CultureInfo.InvariantCulture),
                Morning.AddMinutes(2).AddSeconds(number),
                price: 100_000m + number,
                quantity: 0.001m);
        }

        // Executions that are not of what the agent trades now, each later than all of those: of
        // an order in another symbol, of one on the other market, and of one in the other mode.
        // Their numbers are of other series, and the first is one that the symbol has as well.
        var inAnotherSymbol = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(4), OrderStatus.Filled, symbol: "ETHUSDT");
        var onFutures = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(5), OrderStatus.Filled, market: Market.Futures);
        var inLive = await GiveOrderAsync(application, ada.Id, agent, Morning.AddMinutes(6), OrderStatus.Filled, mode: TradingMode.Live);

        await GiveFillAsync(application, inAnotherSymbol, "9052", Morning.AddHours(1), price: 3_000m);
        await GiveFillAsync(application, onFutures, "501", Morning.AddHours(1));
        await GiveFillAsync(application, inLive, "502", Morning.AddHours(1));

        var fills = await application.OrderRecords.LatestFillsAsync(ada.Id, agent, Cancellation);

        // The latest 50 of the 53, the latest first.
        Assert.Equal(AgentFill.Shown, fills.Count);
        Assert.Equal(
            Enumerable.Range(3, 50).Reverse().Select(number => (9000 + number).ToString(System.Globalization.CultureInfo.InvariantCulture)),
            fills.Select(fill => fill.TradeId));

        // Each with the number that the exchange gave it, its price, its quantity, and its
        // time, and with the side of its order: the last 23 are of the sale.
        Assert.Equal(new AgentFill("9052", OrderSide.Sell, 100_052m, 0.001m, Morning.AddMinutes(2).AddSeconds(52)), fills[0]);
        Assert.Equal(new AgentFill("9003", OrderSide.Buy, 100_003m, 0.001m, Morning.AddMinutes(2).AddSeconds(3)), fills[^1]);
        Assert.Equal(23, fills.Count(fill => fill.Side == OrderSide.Sell));
        Assert.All(fills.Take(23), fill => Assert.Equal(OrderSide.Sell, fill.Side));

        // The agent is given the other symbol: its executions are those in that symbol then.
        application.Database.Execute($"UPDATE agents SET symbol = 'ETHUSDT' WHERE id = '{agent}'");

        Assert.Equal(
            [new AgentFill("9052", OrderSide.Buy, 3_000m, 0.01m, Morning.AddHours(1))],
            await application.OrderRecords.LatestFillsAsync(ada.Id, agent, Cancellation));
    }

    [Fact]
    [ProvesOwnershipOf("orders", "fills")]
    public async Task The_orders_of_an_agent_are_read_by_its_user_alone_and_reading_them_writes_nothing()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Morning, name: "Of Ada");
        var ofGrace = await application.GiveAgentAsync(grace.Id, Morning, name: "Of Grace");

        // Each has an order that a cycle placed and that was executed, and one that rests.
        var adasCycle = Guid.CreateVersion7();
        var gracesCycle = Guid.CreateVersion7();
        var adasEntry = await GiveOrderAsync(application, ada.Id, ofAda, Morning, OrderStatus.Filled, cycleId: adasCycle);
        var gracesEntry = await GiveOrderAsync(application, grace.Id, ofGrace, Morning, OrderStatus.Filled, cycleId: gracesCycle);
        var adasStop = await GiveOrderAsync(application, ada.Id, ofAda, Morning.AddSeconds(1), OrderStatus.Open, OrderPurpose.StopLoss);
        var gracesStop = await GiveOrderAsync(application, grace.Id, ofGrace, Morning.AddSeconds(1), OrderStatus.Open, OrderPurpose.StopLoss);
        await GiveFillAsync(application, adasEntry, "9001", Morning);
        await GiveFillAsync(application, gracesEntry, "9002", Morning);

        var adasBefore = application.RowsOf(ada.Id);
        var gracesBefore = application.RowsOf(grace.Id);
        var orders = application.OrderRecords;

        // An agent of another user is not found, like one that does not exist (NFR-SEC-3), and
        // neither is anything of it: not its orders, not those of its cycle, not its executions.
        foreach (var (userId, agentId) in new[] { (ada.Id, ofGrace), (grace.Id, ofAda), (ada.Id, Guid.NewGuid()), (Guid.NewGuid(), ofGrace) })
        {
            Assert.Null(await orders.OfAgentAsync(userId, agentId, historyPage: 1, Cancellation));
            Assert.Empty(await orders.OfCycleAsync(userId, agentId, gracesCycle, Cancellation));
            Assert.Empty(await orders.OfCycleAsync(userId, agentId, adasCycle, Cancellation));
            Assert.Empty(await orders.LatestFillsAsync(userId, agentId, Cancellation));
        }

        // A user who names their own agent with the cycle of another finds no order of it.
        Assert.Empty(await orders.OfCycleAsync(ada.Id, ofAda, gracesCycle, Cancellation));

        // Each reads their own, and nothing of the other's is in it.
        var adas = await orders.OfAgentAsync(ada.Id, ofAda, historyPage: 1, Cancellation);
        var graces = await orders.OfAgentAsync(grace.Id, ofGrace, historyPage: 1, Cancellation);

        Assert.NotNull(adas);
        Assert.NotNull(graces);
        Assert.Equal([adasStop.Id], adas.Open.Select(order => order.Id));
        Assert.Equal([adasEntry.Id], adas.History.Select(order => order.Id));
        Assert.Equal([gracesStop.Id], graces.Open.Select(order => order.Id));
        Assert.Equal([gracesEntry.Id], graces.History.Select(order => order.Id));

        Assert.Equal([adasEntry.ClientOrderId], (await orders.OfCycleAsync(ada.Id, ofAda, adasCycle, Cancellation)).Select(order => order.ClientOrderId));
        Assert.Equal([gracesEntry.ClientOrderId], (await orders.OfCycleAsync(grace.Id, ofGrace, gracesCycle, Cancellation)).Select(order => order.ClientOrderId));

        Assert.Equal(["9001"], (await orders.LatestFillsAsync(ada.Id, ofAda, Cancellation)).Select(fill => fill.TradeId));
        Assert.Equal(["9002"], (await orders.LatestFillsAsync(grace.Id, ofGrace, Cancellation)).Select(fill => fill.TradeId));

        // It only reads.
        Assert.Equal(adasBefore, application.RowsOf(ada.Id));
        Assert.Equal(gracesBefore, application.RowsOf(grace.Id));
    }

    /// <summary>
    /// Gives an agent an order, stored as the application stores one: of the mode, the market,
    /// and the symbol that the agent has now, unless the test names another, for 0.01 of the
    /// asset. An entry buys at the market, with the protection of the position that it opens, a
    /// stop-loss and a take-profit are stops that sell at their price, and a close sells at the
    /// market. What is executed of it follows from its status: all of an order that is filled,
    /// half of one that is partially filled, and nothing of any other, at 100000. Its status
    /// last changed 5 seconds after it was written.
    /// </summary>
    private static async Task<Order> GiveOrderAsync(
        AccountsApplication application,
        Guid userId,
        Guid agentId,
        DateTimeOffset at,
        OrderStatus status,
        OrderPurpose purpose = OrderPurpose.Entry,
        Guid? cycleId = null,
        TradingMode? mode = null,
        Market? market = null,
        string? symbol = null)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        var agent = await context.Set<Agent>().AsNoTracking().SingleAsync(stored => stored.Id == agentId, Cancellation);
        var id = Guid.CreateVersion7();

        var executed = status switch
        {
            OrderStatus.Filled => 0.01m,
            OrderStatus.PartiallyFilled => 0.005m,
            _ => 0m,
        };

        var price = purpose switch
        {
            OrderPurpose.StopLoss => 99_000m,
            OrderPurpose.TakeProfit => 102_000m,
            _ => (decimal?)null,
        };

        var order = new Order(
            id,
            agentId,
            userId,
            mode ?? agent.Mode,
            market ?? agent.Market,
            symbol ?? agent.Symbol,
            cycleId,
            positionId: null,
            Order.ClientOrderIdOf(id),
            exchangeOrderId: "7001",
            purpose,
            price is null ? OrderType.Market : OrderType.Stop,
            purpose == OrderPurpose.Entry ? OrderSide.Buy : OrderSide.Sell,
            price,
            stopLoss: purpose == OrderPurpose.Entry ? 99_000m : null,
            takeProfit: purpose == OrderPurpose.Entry ? 102_000m : null,
            quantity: 0.01m,
            status,
            executedQuantity: executed,
            averagePrice: executed > 0m ? 100_000m : null,
            exitReason: null,
            sends: 1,
            fillsRecorded: executed > 0m,
            createdAt: at,
            updatedAt: at.AddSeconds(5),
            checkedAt: at.AddSeconds(5),
            pairId: null,
            cancelAfter: null);

        context.Add(order);
        await context.SaveChangesAsync(Cancellation);

        return order;
    }

    /// <summary>Gives an order an execution, stored as the application stores one, with a fee in USDT.</summary>
    private static async Task GiveFillAsync(
        AccountsApplication application, Order order, string tradeId, DateTimeOffset at, decimal price = 100_000m, decimal quantity = 0.01m)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        context.Add(new Fill(Guid.CreateVersion7(), order.Id, order.UserId, tradeId, price, quantity, fee: 0.5m, feeAsset: "USDT", at, feeValue: 0.5m));
        await context.SaveChangesAsync(Cancellation);
    }
}
