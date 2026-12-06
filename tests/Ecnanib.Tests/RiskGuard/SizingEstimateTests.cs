using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.DecisionEngine;
using Microsoft.AspNetCore.Hosting;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.RiskGuard;

/// <summary>
/// Models do not choose quantity or leverage. The system computes quantity from the approved
/// risk fraction, the agent's equity, and the stop distance. On Spot, position value is capped at
/// the agent's equity. On Futures, the system uses the lowest leverage setting that fits the
/// position's margin within the agent's equity, up to the leverage cap, and reduces quantity if
/// the cap would be exceeded (FR-RSK-5). The form of an agent shows what that comes to for its
/// settings, on an example entry. See "What the Risk Guard would size" in docs/risk-guard.md.
/// </summary>
/// <remarks>
/// The exchange of these tests says a price of 60000, and candles that each span 400: so the
/// average true range of 14 candles is 400, and the example stop-loss is 1.5 times that below
/// the price, at 59400, which is 1 percent. The symbol has a price step of 0.1, a quantity step
/// of 0.001, an order of 0.001 at least and 1000 at most, and a least value of 5. The agent
/// risks 1.5 percent a trade, and has a leverage cap of 4, unless a test says otherwise.
/// </remarks>
public class SizingEstimateTests
{
    private const decimal Price = 60000m;
    private const decimal Stop = 59400m;
    private const decimal Distance = 600m;

    private static readonly AgentRisk Risk = new(
        RiskPerTradePercent: 1.5m,
        MinRewardToRisk: 1.75m,
        LeverageCap: 4,
        LiquidationBuffer: 2.5m,
        DailyLossPercent: 5m,
        DrawdownPercent: 20m,
        MaxEntryDistancePercent: 0.8m);

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_estimate_is_what_the_Risk_Guard_computes_for_a_long_entry_at_the_price_with_a_stop_of_one_and_a_half_true_ranges()
    {
        using var estimating = new Estimating();

        var estimate = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk);

        // The example as the Risk Guard is asked it, written out here: a long entry at the
        // market, with its stop-loss 600 below the price and its take-profit 1.75 times that
        // above it, risking all of the agent's risk per trade, of an agent that holds nothing
        // and has lost nothing.
        var check = GuardCheck.Of(ExampleOf(Market.Futures, capital: 10000m, Risk, GuardCases.Symbol));

        // Every rule holds for it: the example is a plan that the Risk Guard would accept.
        Assert.True(check.IsAccepted, string.Join(", ", check.InTheWay.Select(rule => rule.Rule)));

        // 1.5 percent of 10000 is 150, and 150 over 600 is 0.25, worth 15000: that takes a
        // leverage of 2 to fit within the equity.
        Assert.Equal(new OrderSize(Quantity: 0.25m, Leverage: 2), check.Size);
        Assert.Equal(
            new SizingEstimate(
                SizingEstimateOutcome.Sized,
                Price,
                StopDistance: Distance,
                StopPercent: 1m,
                check.Size!.Quantity,
                Value: 15000m,
                check.Size.Leverage,
                RiskAtStop: 150m,
                CappedBy: null),
            estimate);

        // It read what a cycle of the agent would: the price and the rules of the symbol, once
        // each, and the closed candles of the agent's own timeframe, market, and environment.
        Assert.Equal((1, 1), (estimating.Market.AskedPrices, estimating.Market.AskedSymbols));
        Assert.Equal(
            [new AskedCandles(Market.Futures, TradingMode.Demo, "BTCUSDT", CandleInterval.OneHour)],
            estimating.Market.Asked);
        Assert.Empty(estimating.Market.AskedFutures);

        // And it stored nothing: no check, no cycle, and no order.
        Assert.All(
            new[] { "risk_checks", "risk_check_rules", "decision_cycles", "orders", "positions" },
            table => Assert.Equal(0, estimating.Application.Database.Scalar<long>($"SELECT count(*) FROM {table}")));
    }

    [Fact]
    public async Task The_estimate_equals_the_check_of_the_same_example_for_every_capital_and_setting()
    {
        using var estimating = new Estimating();

        decimal[] capitals = [10m, 60m, 399m, 400m, 1000m, 2500m, 10000m, 123456.78m, 5_000_000m];
        decimal[] risks = [0.25m, 0.5m, 1m, 1.5m, 3m, 5m];
        int[] caps = [1, 2, 4, 10];
        var compared = 0;

        foreach (var market in Enum.GetValues<Market>())
        {
            foreach (var capital in capitals)
            {
                foreach (var percent in risks)
                {
                    foreach (var cap in caps)
                    {
                        var risk = Risk with { RiskPerTradePercent = percent, LeverageCap = cap };
                        var check = GuardCheck.Of(ExampleOf(market, capital, risk, GuardCases.Symbol));
                        var estimate = await estimating.OfAsync(market, capital, risk);
                        var size = check.Size!;

                        // The size is the one that the check computed, to the last digit, and
                        // the rest follows from it: nothing is sized apart from the Risk Guard.
                        Assert.Equal((size.Quantity, size.Leverage), (estimate.Quantity, estimate.Leverage));
                        Assert.Equal((size.Quantity * Price, size.Quantity * Distance), (estimate.Value, estimate.RiskAtStop));
                        Assert.Equal((Price, Distance, 1m), (estimate.Price, estimate.StopDistance, estimate.StopPercent));

                        // The exchange takes it when the two rules of its minimums hold.
                        var taken = check.Of(GuardRule.MinimumQuantity).Outcome == RuleOutcome.Passed
                            && check.Of(GuardRule.MinimumValue).Outcome == RuleOutcome.Passed;

                        Assert.Equal(taken ? SizingEstimateOutcome.Sized : SizingEstimateOutcome.BelowExchangeMinimum, estimate.Outcome);

                        // What is lost at the stop-loss is never more than the risk per trade,
                        // and it is less by a step or more exactly when something capped it.
                        var risked = capital * percent / 100m;

                        Assert.True(estimate.RiskAtStop <= risked);
                        Assert.Equal(
                            size.Quantity > 0m && (size.Quantity + GuardCases.Symbol.QuantityStep) * Distance <= risked,
                            estimate.CappedBy is not null);
                        // The symbol takes 1000 in an order, which none of these comes to: so
                        // what caps a size here is what the position may be worth on its market.
                        var worth = market == Market.Spot ? SizingCap.Equity : SizingCap.LeverageCap;

                        Assert.True(
                            estimate.CappedBy is null || estimate.CappedBy == worth,
                            $"{market}, {capital}, {percent} percent, a cap of {cap}: {estimate.CappedBy}");

                        compared++;
                    }
                }
            }
        }

        Assert.Equal(2 * 9 * 6 * 4, compared);
    }

    [Fact]
    public async Task On_Spot_the_position_is_capped_at_the_equity_and_the_estimate_says_so()
    {
        using var estimating = new Estimating();

        // 150 over 600 is 0.25, which would be worth 15000. An equity of 10000 buys 0.1666,
        // which is 0.166 on the step, worth 9960. What is lost at the stop-loss is 99.6 then.
        var capped = await estimating.OfAsync(Market.Spot, capital: 10000m, Risk);

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.Sized, Price, Distance, 1m, Quantity: 0.166m, Value: 9960m, Leverage: 1, RiskAtStop: 99.6m, SizingCap.Equity),
            capped);

        // Risking a third of that, 50 over 600 is 0.0833: 0.083, worth 4980, which the equity
        // holds. Nothing capped it: the step alone keeps the risk a little below 50.
        var within = await estimating.OfAsync(Market.Spot, capital: 10000m, Risk with { RiskPerTradePercent = 0.5m });

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.Sized, Price, Distance, 1m, Quantity: 0.083m, Value: 4980m, Leverage: 1, RiskAtStop: 49.8m, CappedBy: null),
            within);

        // The cap is the one that holds the size: the same settings on Futures, where the
        // equity is the margin of four times as much, come to all of 0.25.
        Assert.Equal((0.25m, (SizingCap?)null), await SizedAsync(estimating, Market.Futures, 10000m, Risk));
    }

    [Fact]
    public async Task On_Futures_the_leverage_is_the_lowest_that_fits_and_the_quantity_is_reduced_to_the_leverage_cap()
    {
        using var estimating = new Estimating();

        // Risking 5 percent, 500 over 600 is 0.8333, which would be worth 50000. Four times
        // the equity buys 0.6666: 0.666, worth 39960, at a leverage of 4.
        var capped = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk with { RiskPerTradePercent = 5m });

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.Sized, Price, Distance, 1m, Quantity: 0.666m, Value: 39960m, Leverage: 4, RiskAtStop: 399.6m, SizingCap.LeverageCap),
            capped);

        // With a leverage cap of 10 the equity is the margin of 100000: all of 0.833, worth
        // 49980, at a leverage of 5, which is the lowest that fits.
        var within = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk with { RiskPerTradePercent = 5m, LeverageCap = 10 });

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.Sized, Price, Distance, 1m, Quantity: 0.833m, Value: 49980m, Leverage: 5, RiskAtStop: 499.8m, CappedBy: null),
            within);

        // A leverage cap of 1 is the cap of Spot, under its own name.
        Assert.Equal((0.166m, (SizingCap?)SizingCap.LeverageCap), await SizedAsync(estimating, Market.Futures, 10000m, Risk with { LeverageCap = 1 }));
    }

    [Fact]
    public async Task An_order_is_for_at_most_what_the_exchange_takes_and_the_estimate_says_so()
    {
        using var estimating = new Estimating();

        // The exchange takes 0.1 in an order at the most: 0.25 is reduced to it.
        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MaxQuantity = 0.1m }];

        var capped = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk);

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.Sized, Price, Distance, 1m, Quantity: 0.1m, Value: 6000m, Leverage: 1, RiskAtStop: 60m, SizingCap.SymbolMaximum),
            capped);

        // So is it on Spot, where the equity buys 0.1666, which is more than the exchange takes.
        // Where both end at the same step, the one that allows less is said: a most quantity
        // of 0.1665 is less than the equity buys, and one of 0.1669 is more.
        Assert.Equal((0.1m, (SizingCap?)SizingCap.SymbolMaximum), await SizedAsync(estimating, Market.Spot, 10000m, Risk));

        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MaxQuantity = 0.1665m }];
        Assert.Equal((0.166m, (SizingCap?)SizingCap.SymbolMaximum), await SizedAsync(estimating, Market.Spot, 10000m, Risk));

        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MaxQuantity = 0.1669m }];
        Assert.Equal((0.166m, (SizingCap?)SizingCap.Equity), await SizedAsync(estimating, Market.Spot, 10000m, Risk));

        // With no most quantity, which the exchange writes as zero, nothing of it caps.
        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MaxQuantity = 0m }];
        Assert.Equal((0.25m, (SizingCap?)null), await SizedAsync(estimating, Market.Futures, 10000m, Risk));
    }

    [Fact]
    public async Task A_size_below_a_minimum_of_the_exchange_is_said_and_is_never_raised_to_it()
    {
        using var estimating = new Estimating();

        // A capital of 10 buys 0.000166 on Spot, which is less than one step: no quantity.
        var nothing = await estimating.OfAsync(Market.Spot, capital: 10m, Risk);

        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.BelowExchangeMinimum, Price, Distance, 1m, Quantity: 0m, Value: 0m, Leverage: 1, RiskAtStop: 0m, CappedBy: null),
            nothing);

        // The least value of an order: a capital of 100 buys 0.001 on Spot, worth 60, and the
        // exchange takes no order below 100. The quantity is said as it was computed.
        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MinValue = 100m }];

        var worthTooLittle = await estimating.OfAsync(Market.Spot, capital: 100m, Risk);

        Assert.Equal(
            (SizingEstimateOutcome.BelowExchangeMinimum, 0.001m, 60m, (SizingCap?)SizingCap.Equity),
            (worthTooLittle.Outcome, worthTooLittle.Quantity, worthTooLittle.Value, worthTooLittle.CappedBy));

        // A value at the minimum is taken: 0.002, worth 120, of a least value of 120.
        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MinValue = 120m }];
        Assert.Equal(SizingEstimateOutcome.Sized, (await estimating.OfAsync(Market.Spot, capital: 120m, Risk)).Outcome);

        // The least quantity of an order: 5.985 over 600 is 0.009975, which is 0.009, and the
        // exchange takes no order below 0.01. With 6 at risk it is 0.01, which it takes.
        estimating.Market.Symbols = _ => [StandInMarket.Listed("BTCUSDT") with { MinQuantity = 0.01m }];

        var tooSmall = await estimating.OfAsync(Market.Futures, capital: 399m, Risk);
        var atTheLeast = await estimating.OfAsync(Market.Futures, capital: 400m, Risk);

        Assert.Equal((SizingEstimateOutcome.BelowExchangeMinimum, 0.009m, (SizingCap?)null), (tooSmall.Outcome, tooSmall.Quantity, tooSmall.CappedBy));
        Assert.Equal((SizingEstimateOutcome.Sized, 0.01m), (atTheLeast.Outcome, atTheLeast.Quantity));

        // A capital that is no capital comes to no order, and fails nothing.
        var noCapital = await estimating.OfAsync(Market.Spot, capital: 0m, Risk);

        Assert.Equal((SizingEstimateOutcome.BelowExchangeMinimum, 0m, 1), (noCapital.Outcome, noCapital.Quantity, noCapital.Leverage));
    }

    [Fact]
    public async Task The_example_stop_is_from_the_candles_that_a_cycle_would_use_on_the_price_step_of_the_symbol()
    {
        using var estimating = new Estimating();

        // The candles of the stand-in, which differ from one another, in place of the even
        // ones: the average true range is what a data package says of the same candles.
        estimating.Market.Candles = null;

        var candles = StandInMarket.Through(Morning, CandleInterval.FourHours).Candles;
        var trueRange = Indicators.AverageTrueRange(candles, Indicators.TrueRangePeriod)!.Value;

        Assert.Equal(Indicators.Of(candles).Atr14, trueRange);

        // One and a half of them below the price, on the price step of 0.1 below that: never
        // nearer than the example says.
        var stop = Math.Floor((Price - (SizingEstimate.StopInAtr * trueRange)) / 0.1m) * 0.1m;

        Assert.NotEqual(Price - (SizingEstimate.StopInAtr * trueRange), stop);

        var estimate = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk, Timeframe.FourHours);
        var check = GuardCheck.Of(ExampleOf(Market.Futures, 10000m, Risk, GuardCases.Symbol, stop));

        Assert.Equal((Price - stop, (Price - stop) / Price * 100m), (estimate.StopDistance, estimate.StopPercent));
        Assert.Equal((check.Size!.Quantity, check.Size.Leverage), (estimate.Quantity, estimate.Leverage));
        Assert.Equal(CandleInterval.FourHours, Assert.Single(estimating.Market.Asked).Interval);

        // Both prices of the example are on the step, so the rule of the price step holds for it.
        Assert.Equal(RuleOutcome.Passed, check.Of(GuardRule.PriceStep).Outcome);

        // The price is the one of now: at 30000 the example enters there, with its stop-loss
        // as far below.
        estimating.Market.Price = 30000m;

        var lower = await estimating.OfAsync(Market.Futures, capital: 10000m, Risk, Timeframe.FourHours);

        Assert.Equal((30000m, estimate.StopDistance), (lower.Price, lower.StopDistance));
    }

    [Fact]
    public async Task Without_the_market_data_nothing_is_estimated()
    {
        using var estimating = new Estimating();

        async Task<SizingEstimate> AskedAsync(string symbol = "BTCUSDT") =>
            await estimating.Application.SizingEstimates.OfAsync(
                Market.Spot, TradingMode.Demo, symbol, Timeframe.OneHour, 10000m, Risk, Cancellation);

        Assert.Equal(SizingEstimateOutcome.Sized, (await AskedAsync()).Outcome);

        // The exchange gave no price.
        estimating.Market.PriceOutcome = ExchangeCallOutcome.Failed;
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());
        estimating.Market.PriceOutcome = ExchangeCallOutcome.Succeeded;

        // It did not say the rules of the symbols, or the market does not have the symbol.
        estimating.Market.SymbolsOutcome = ExchangeCallOutcome.Failed;
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());
        estimating.Market.SymbolsOutcome = ExchangeCallOutcome.Succeeded;

        estimating.Market.Symbols = _ => [StandInMarket.Listed("SOLUSDT")];
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());
        estimating.Market.Symbols = null;

        // It gave no candles, fewer than the average true range takes, or candles that did
        // not move: there is no example stop then.
        estimating.Market.Candles = _ => StandInMarket.NoCandles(ExchangeCallOutcome.Failed);
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());

        estimating.Market.Candles = _ => Even(candles: Indicators.TrueRangePeriod - 1, range: 400m);
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());

        estimating.Market.Candles = _ => Even(candles: 30, range: 0m);
        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync());

        estimating.Market.Candles = _ => Even(candles: Indicators.TrueRangePeriod, range: 400m);
        Assert.Equal(SizingEstimateOutcome.Sized, (await AskedAsync()).Outcome);

        // A symbol that the configuration file does not list is asked of nothing: a form may
        // bring anything.
        var (prices, symbols, candleAsks) = (estimating.Market.AskedPrices, estimating.Market.AskedSymbols, estimating.Market.Asked.Count);

        Assert.Equal(SizingEstimate.NoMarketData, await AskedAsync("DOGEUSDT"));
        Assert.Equal((prices, symbols, candleAsks), (estimating.Market.AskedPrices, estimating.Market.AskedSymbols, estimating.Market.Asked.Count));

        // An estimate with no market data says nothing but that.
        Assert.Equal(
            new SizingEstimate(SizingEstimateOutcome.NoMarketData, null, null, null, null, null, null, null, null),
            SizingEstimate.NoMarketData);
    }

    /// <summary>The quantity of an estimate with what capped it, for an estimate that is sized.</summary>
    private static async Task<(decimal? Quantity, SizingCap? CappedBy)> SizedAsync(Estimating estimating, Market market, decimal capital, AgentRisk risk)
    {
        var estimate = await estimating.OfAsync(market, capital, risk);

        Assert.Equal(SizingEstimateOutcome.Sized, estimate.Outcome);

        return (estimate.Quantity, estimate.CappedBy);
    }

    /// <summary>
    /// The example as a case of the Risk Guard, made here by hand from what the exchange of the
    /// tests says: so that an estimate is held to the check of the Risk Guard, and to nothing
    /// that the estimate itself works out.
    /// </summary>
    private static GuardCase ExampleOf(Market market, decimal capital, AgentRisk risk, SymbolRules symbol, decimal stop = Stop) =>
        new(
            GuardedAction.OpenLong,
            market,
            EntryPrice: null,
            StopLoss: stop,

            // The least reward-to-risk ratio of the agent away from the price, up onto the price step.
            TakeProfit: Math.Ceiling((Price + (risk.MinRewardToRisk * (Price - stop))) / symbol.PriceStep) * symbol.PriceStep,
            RiskFraction: risk.RiskPerTradePercent / 100m,
            CurrentPrice: Price,
            SymbolsKnown: true,
            symbol,
            new GuardLimits(
                risk.RiskPerTradePercent,
                risk.MinRewardToRisk,
                risk.MaxEntryDistancePercent,
                risk.LeverageCap,
                risk.LiquidationBuffer,
                risk.DailyLossPercent,
                risk.DrawdownPercent),
            Position: null,
            Equity: capital,
            EquityAtDayStart: capital,
            PeakEquity: capital,
            SinceClose: TimeSpan.Zero,

            // The stale limit of an hour in the file of the tests.
            StaleLimit: TimeSpan.FromSeconds(200),
            ModePermitted: true,
            MarketPermitted: true,
            GlobalHalt: false);

    /// <summary>
    /// A reading of closed candles that are all alike: each opens and closes at the price, and
    /// spans a range around it. So the true range of each is that range, and so is their average.
    /// </summary>
    private static ExchangeCandles Even(int candles, decimal range) =>
        new(
            ExchangeCallOutcome.Succeeded,
            [
                .. Enumerable.Range(0, candles).Select(candle => new ExchangeCandle(
                    Morning.AddHours(candle - candles - 1),
                    Morning.AddHours(candle - candles),
                    Open: Price,
                    High: Price + (range / 2m),
                    Low: Price - (range / 2m),
                    Close: Price,
                    Volume: 100m)),
            ],
            Morning);

    /// <summary>
    /// The application with an exchange of the test's: a price of 60000, the symbols of the file
    /// with the rules of the tests, and closed candles that each span 400, unless a test says
    /// otherwise.
    /// </summary>
    private sealed class Estimating : IDisposable
    {
        public Estimating()
        {
            var clock = new TestClock(Morning);

            Market = new StandInMarket(clock) { Candles = _ => Even(candles: 30, range: 400m) };
            Application = new AccountsApplication(
                clock: clock,
                host: builder => builder.ConfigureServices(services => services.AddSingleton<IExchangeMarketData>(Market)));
        }

        public AccountsApplication Application { get; }

        /// <summary>What stands for the market data of the exchange.</summary>
        public StandInMarket Market { get; }

        /// <summary>The estimate for an agent in Demo that trades BTCUSDT.</summary>
        public Task<SizingEstimate> OfAsync(Market market, decimal capital, AgentRisk risk, Timeframe timeframe = Timeframe.OneHour) =>
            Application.SizingEstimates.OfAsync(market, TradingMode.Demo, "BTCUSDT", timeframe, capital, risk, Cancellation);

        public void Dispose() => Application.Dispose();
    }
}
