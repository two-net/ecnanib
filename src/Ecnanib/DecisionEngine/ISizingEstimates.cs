using Ecnanib.Agents;
using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Settings;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// What the Risk Guard would size for an agent with a capital and risk settings, on an example
/// entry: so that the form of an agent shows what its settings come to before the agent trades
/// (FR-RSK-5). See "What the Risk Guard would size" in docs/risk-guard.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>The size is the Risk Guard's own.</b> The example is checked by
/// <see cref="GuardCheck.Of"/>, as the plan of a cycle is, and the estimate says the quantity and
/// the leverage of that check: nothing here computes a size, and models choose neither.
/// </para>
/// <para>
/// <b>The example is a long entry at the market,</b> at the price that the symbol last traded
/// at, with a stop-loss <see cref="SizingEstimate.StopInAtr"/> times the average true range of
/// 14 candles below it. The average true range is that of the closed candles of the timeframe,
/// which are the candles that a cycle of the agent would be handed, worked out as a data package
/// works it out. No prompt prescribes a stop distance, so it is an example and is said as one:
/// the plan of a cycle names its own stop-loss, and its order is sized by that.
/// </para>
/// <para>
/// <b>It leads to no order, and nothing that it answers can.</b> An estimate is numbers. What
/// places an order takes the result of a check of the plan of a cycle, which only
/// <see cref="PlanChecks"/> makes (FR-RSK-3).
/// </para>
/// <para>
/// It takes no user and no credential: what it reads is the market data that every agent
/// shares, read once and shared by the gateway (FR-BIN-3). It stores nothing.
/// </para>
/// </remarks>
public interface ISizingEstimates
{
    /// <summary>The size that the Risk Guard computes for the example entry of a symbol, now.</summary>
    /// <param name="market">The market of the agent.</param>
    /// <param name="mode">The environment whose market data the example is of: the one that the agent trades in.</param>
    /// <param name="symbol">The symbol of the agent. One that the configuration file does not list has no market data.</param>
    /// <param name="timeframe">The timeframe of the agent, whose candles the example stop is from.</param>
    /// <param name="capital">The capital that is allocated to the agent, which is its equity before it trades.</param>
    /// <param name="risk">The risk settings of the agent, as they are entered.</param>
    /// <param name="cancellationToken">Ends the wait for the market data.</param>
    Task<SizingEstimate> OfAsync(
        Market market,
        TradingMode mode,
        string symbol,
        Timeframe timeframe,
        decimal capital,
        AgentRisk risk,
        CancellationToken cancellationToken);
}

/// <summary>How an estimate of a size ended.</summary>
public enum SizingEstimateOutcome
{
    /// <summary>The Risk Guard computed a size that the exchange takes as an order.</summary>
    Sized,

    /// <summary>
    /// The size that the Risk Guard computed is below the least quantity or the least value of
    /// an order in the symbol, or comes to no quantity at all. The Risk Guard rejects such an
    /// entry, and never raises a quantity to a minimum.
    /// </summary>
    BelowExchangeMinimum,

    /// <summary>
    /// The exchange did not give what the example is made from: the price, the rules of the
    /// symbol, or enough closed candles for the average true range. Nothing is estimated.
    /// </summary>
    NoMarketData,
}

/// <summary>What kept the size of an estimate below what its risk alone would buy (FR-RSK-5).</summary>
public enum SizingCap
{
    /// <summary>On Spot, a position is worth at most the equity of the agent.</summary>
    Equity,

    /// <summary>On Futures, a position is worth at most the equity of the agent times its leverage cap.</summary>
    LeverageCap,

    /// <summary>The exchange takes no more than a most quantity in one order of the symbol.</summary>
    SymbolMaximum,
}

/// <summary>
/// What the Risk Guard would size for an example entry, with what the example is (FR-RSK-5).
/// Every amount is in the asset that the symbol is priced in, and the quantity in the asset that
/// is traded. Everything but the outcome is null where there is no market data.
/// </summary>
/// <remarks>
/// It says the size, and whether the exchange takes it. It is not the verdict of a check: the
/// rules that are of a moment or of an account, such as the stale limit, the loss limits, and
/// the global halt, are asked when a plan is checked, and say nothing of a setting.
/// </remarks>
/// <param name="Outcome">How the estimate ended.</param>
/// <param name="Price">The price that the symbol last traded at, which the example enters at.</param>
/// <param name="StopDistance">How far the example stop-loss is below that price: <see cref="StopInAtr"/> times the average true range, on the price step of the symbol.</param>
/// <param name="StopPercent">That distance in percent of the price.</param>
/// <param name="Quantity">The quantity that the Risk Guard computed. Zero when the settings come to no order.</param>
/// <param name="Value">What that quantity is worth at the price.</param>
/// <param name="Leverage">The leverage that the Risk Guard computed: the lowest that fits on Futures, and 1 on Spot.</param>
/// <param name="RiskAtStop">What is lost when the example stop-loss is hit, before fees: the quantity times the distance.</param>
/// <param name="CappedBy">What kept the quantity below what the risk per trade alone would buy, or null when nothing did.</param>
public sealed record SizingEstimate(
    SizingEstimateOutcome Outcome,
    decimal? Price,
    decimal? StopDistance,
    decimal? StopPercent,
    decimal? Quantity,
    decimal? Value,
    int? Leverage,
    decimal? RiskAtStop,
    SizingCap? CappedBy)
{
    /// <summary>
    /// How many average true ranges of 14 candles the example stop-loss is from the price. It is
    /// an example, and no rule: a page that shows an estimate says so.
    /// </summary>
    public const decimal StopInAtr = 1.5m;

    /// <summary>The estimate where the exchange did not give what the example is made from.</summary>
    public static SizingEstimate NoMarketData { get; } =
        new(SizingEstimateOutcome.NoMarketData, null, null, null, null, null, null, null, null);
}

/// <summary>Makes the example entry from the shared market data, and has the Risk Guard size it.</summary>
internal sealed class SizingEstimates(IExchangeMarketData marketData, TradingSettings settings, BinanceSettings binance) : ISizingEstimates
{
    // What a quantity is on where the symbol has no quantity step, as the Risk Guard rounds it.
    private const decimal SmallestStep = 0.00000001m;

    public async Task<SizingEstimate> OfAsync(
        Market market,
        TradingMode mode,
        string symbol,
        Timeframe timeframe,
        decimal capital,
        AgentRisk risk,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(symbol);
        ArgumentNullException.ThrowIfNull(risk);

        // The gateway serves the symbols of the configuration file, and no other: a form may
        // bring anything, and what it brought is asked of nothing.
        if (!binance.Symbols.Contains(symbol, StringComparer.Ordinal))
        {
            return SizingEstimate.NoMarketData;
        }

        // All at once. The gateway shares each read with whatever else asks (FR-BIN-3): the
        // price counts for a second, the rules of the symbols for an hour, and the candles are
        // those that the cycles of the symbol read.
        var pricing = marketData.GetPriceAsync(market, mode, symbol, cancellationToken);
        var listing = marketData.GetSymbolsAsync(market, mode, cancellationToken);
        var reading = marketData.GetCandlesAsync(market, mode, symbol, CandleIntervals.Of(timeframe), cancellationToken);

        await Task.WhenAll(pricing, listing, reading);

        var price = await pricing;
        var symbols = await listing;
        var candles = await reading;

        if (price.Outcome != ExchangeCallOutcome.Succeeded
            || symbols.Outcome != ExchangeCallOutcome.Succeeded
            || candles.Outcome != ExchangeCallOutcome.Succeeded
            || price.Price is not { } last
            || symbols.Symbols.FirstOrDefault(listed => listed.Symbol == symbol) is not { } listedSymbol)
        {
            return SizingEstimate.NoMarketData;
        }

        // As a data package works it out: from every closed candle that the exchange gave.
        if (Indicators.AverageTrueRange(candles.Candles, Indicators.TrueRangePeriod) is not { } trueRange
            || ExampleOf(market, last, trueRange, listedSymbol, capital, risk, settings.StaleSeconds.Of(timeframe)) is not { } example)
        {
            return SizingEstimate.NoMarketData;
        }

        // The Risk Guard checks the example as it checks a plan, and its result says the size.
        return Read(GuardCheck.Of(example));
    }

    /// <summary>
    /// The example as a case of the Risk Guard: a long entry at the market, with its stop-loss
    /// below the price by the example distance and its take-profit at the least reward-to-risk
    /// ratio of the agent, both on the price step of the symbol. The agent holds nothing and has
    /// lost nothing: its equity is its capital. Null where the candles give no stop-loss that is
    /// a price below the entry.
    /// </summary>
    private static GuardCase? ExampleOf(
        Market market, decimal price, decimal trueRange, ExchangeSymbol symbol, decimal capital, AgentRisk risk, TimeSpan staleLimit)
    {
        // Down onto the step, so that the stop-loss is never nearer than the example says.
        var stop = OnStep(price - (SizingEstimate.StopInAtr * trueRange), symbol.PriceStep, up: false);

        if (stop <= 0m || stop >= price)
        {
            return null;
        }

        return new GuardCase(
            GuardedAction.OpenLong,
            market,
            EntryPrice: null,
            StopLoss: stop,
            TakeProfit: TargetOf(price, stop, risk.MinRewardToRisk, symbol.PriceStep),

            // All of the agent's risk per trade: the most that the Risk Manager can leave a plan.
            RiskFraction: risk.RiskPerTradePercent / 100m,
            CurrentPrice: price,
            SymbolsKnown: true,
            new SymbolRules(symbol.Trading, symbol.PriceStep, symbol.QuantityStep, symbol.MinQuantity, symbol.MaxQuantity, symbol.MinValue),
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
            StaleLimit: staleLimit,
            ModePermitted: true,
            MarketPermitted: true,
            GlobalHalt: false);
    }

    /// <summary>
    /// The take-profit of the example: the least reward-to-risk ratio of the agent away from the
    /// price, up onto the step, so that the ratio is met. Null where it cannot be worked out,
    /// which changes no size.
    /// </summary>
    private static decimal? TargetOf(decimal price, decimal stop, decimal rewardToRisk, decimal step)
    {
        try
        {
            return OnStep(price + (rewardToRisk * (price - stop)), step, up: true);
        }
        catch (OverflowException)
        {
            return null;
        }
    }

    /// <summary>A price on the price step of its symbol: the next one down, or the next one up. A step of zero or less is no rule.</summary>
    private static decimal OnStep(decimal price, decimal step, bool up)
    {
        if (step <= 0m)
        {
            return price;
        }

        var steps = price / step;

        return (up ? Math.Ceiling(steps) : Math.Floor(steps)) * step;
    }

    /// <summary>What a check of the example says, as an estimate: the size that it computed, and whether the exchange takes it.</summary>
    private static SizingEstimate Read(GuardResult result)
    {
        var example = result.Case;

        if (result.Size is not { } size || example.CurrentPrice is not { } price || example.StopLoss is not { } stop || example.Symbol is not { } symbol)
        {
            // A fact that the size follows from was not there.
            return SizingEstimate.NoMarketData;
        }

        var distance = price - stop;

        // The exchange takes the order when the two rules of its minimums hold for the size
        // that was computed. A size of no quantity fails both.
        var taken = result.Of(GuardRule.MinimumQuantity).Outcome == RuleOutcome.Passed
            && result.Of(GuardRule.MinimumValue).Outcome == RuleOutcome.Passed;

        return new SizingEstimate(
            taken ? SizingEstimateOutcome.Sized : SizingEstimateOutcome.BelowExchangeMinimum,
            price,
            distance,
            distance / price * 100m,
            size.Quantity,
            size.Quantity * price,
            size.Leverage,
            size.Quantity * distance,
            CapOf(example, symbol, size.Quantity, price, distance));
    }

    /// <summary>
    /// What kept the quantity that the Risk Guard computed below what the risk alone would buy:
    /// the bound that one step more would break, where the risk would still allow that step.
    /// It reads the size, and computes none.
    /// </summary>
    private static SizingCap? CapOf(GuardCase example, SymbolRules symbol, decimal quantity, decimal price, decimal distance)
    {
        if (quantity <= 0m)
        {
            return null;
        }

        var next = quantity + (symbol.QuantityStep > 0m ? symbol.QuantityStep : SmallestStep);

        // What is lost at the stop-loss is the share of the equity that the example risks, and
        // the agent's risk per trade at most. Where one step more would be more than that, it
        // is the risk that the size is held to, and no cap.
        var risked = example.Equity * Math.Min(example.RiskFraction ?? 0m, example.Limits.RiskPerTradePercent / 100m);

        if (next * distance > risked)
        {
            return null;
        }

        // The most that a position is worth (FR-RSK-5): the equity on Spot, and the equity
        // times the leverage cap on Futures.
        var onFutures = example.Market == Market.Futures;
        var mostValue = onFutures
            ? example.Equity * example.Limits.LeverageCap
            : example.Equity * FixedLimits.SpotPositionPercentOfEquity / 100m;

        var overValue = next * price > mostValue;
        var overMaximum = symbol.MaxQuantity > 0m && next > symbol.MaxQuantity;
        var worth = onFutures ? SizingCap.LeverageCap : SizingCap.Equity;

        return (overValue, overMaximum) switch
        {
            // Both would be broken: the one that allows less is the one that held the size.
            (true, true) => symbol.MaxQuantity * price < mostValue ? SizingCap.SymbolMaximum : worth,
            (true, false) => worth,
            (false, true) => SizingCap.SymbolMaximum,
            _ => null,
        };
    }
}
