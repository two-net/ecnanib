using Ecnanib.Shared;

namespace Ecnanib.ExchangeGateway;

/// <summary>
/// The length of a candle that the gateway reads: the four timeframes that an agent can work on,
/// and the week, which is the context of the longer ones (SRS 4.6). See docs/exchange.md.
/// </summary>
public enum CandleInterval
{
    /// <summary>15 minutes.</summary>
    FifteenMinutes,

    /// <summary>1 hour.</summary>
    OneHour,

    /// <summary>4 hours.</summary>
    FourHours,

    /// <summary>1 day, from midnight in UTC.</summary>
    OneDay,

    /// <summary>1 week, from Monday at midnight in UTC.</summary>
    OneWeek,
}

/// <summary>The lengths of a candle that the timeframes of an agent are.</summary>
public static class CandleIntervals
{
    /// <summary>
    /// The length of the candles that an agent on a timeframe works on: the member of the same
    /// name. A cycle asks for the candles of its timeframe with it.
    /// </summary>
    public static CandleInterval Of(Timeframe timeframe) => timeframe switch
    {
        Timeframe.FifteenMinutes => CandleInterval.FifteenMinutes,
        Timeframe.OneHour => CandleInterval.OneHour,
        Timeframe.FourHours => CandleInterval.FourHours,
        Timeframe.OneDay => CandleInterval.OneDay,
        _ => throw new ArgumentOutOfRangeException(nameof(timeframe), timeframe, "The timeframe has no candles."),
    };
}

/// <summary>What reading the candles of a symbol gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="Candles">
/// The newest closed candles, oldest first, when the read succeeded, and nothing otherwise. The
/// candle that is in progress is not among them. They are whole or they are none: a part of them
/// would look like a gap in the market.
/// </param>
/// <param name="ReadAt">
/// When the read that they are of was sent, by the clock of the service. It is there when the
/// read succeeded: what is shared was read a moment ago, and this says when.
/// </param>
public sealed record ExchangeCandles(ExchangeCallOutcome Outcome, IReadOnlyList<ExchangeCandle> Candles, DateTimeOffset? ReadAt)
{
    /// <summary>The most candles that a read gives. An asker takes the newest that it needs.</summary>
    public const int Most = 498;

    public IReadOnlyList<ExchangeCandle> Candles { get; } = Outcome == ExchangeCallOutcome.Succeeded || Candles.Count == 0
        ? Candles
        : throw new ArgumentException("A reading has candles only when it succeeded.", nameof(Candles));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);
}

/// <summary>One closed candle.</summary>
/// <param name="OpenedAt">When it began.</param>
/// <param name="ClosedAt">When it ended, which is when the next one began: the close that a cycle starts at.</param>
/// <param name="Open">The first price.</param>
/// <param name="High">The highest price.</param>
/// <param name="Low">The lowest price.</param>
/// <param name="Close">The last price.</param>
/// <param name="Volume">How much was traded, in the base asset.</param>
public sealed record ExchangeCandle(
    DateTimeOffset OpenedAt, DateTimeOffset ClosedAt, decimal Open, decimal High, decimal Low, decimal Close, decimal Volume);

/// <summary>What reading the price of a symbol gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="Price">The price that the symbol last traded at. It is there when the read succeeded, and never otherwise.</param>
/// <param name="ReadAt">When the read was sent, by the clock of the service. It is there when the read succeeded.</param>
public sealed record ExchangePrice(ExchangeCallOutcome Outcome, decimal? Price, DateTimeOffset? ReadAt)
{
    public decimal? Price { get; } = MarketReading.Value(Outcome, Price, nameof(Price));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);
}

/// <summary>What reading the statistics of a symbol over the last 24 hours gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="LastPrice">The price that the symbol last traded at.</param>
/// <param name="Change">
/// How far that is from the price of 24 hours before, in the asset that the symbol is priced
/// in: above zero when the price rose, and below it when it fell.
/// </param>
/// <param name="ChangePercent">The same in percent of the price of 24 hours before: <c>1.5</c> is 1.5 percent.</param>
/// <param name="High">The highest price of the 24 hours.</param>
/// <param name="Low">The lowest price of the 24 hours.</param>
/// <param name="BaseVolume">How much was traded in the 24 hours, in the asset that is traded.</param>
/// <param name="QuoteVolume">The same in the asset that the symbol is priced in.</param>
/// <param name="ReadAt">When the read was sent, by the clock of the service.</param>
/// <remarks>
/// All of them are there when the read succeeded, and never otherwise. The 24 hours are the
/// last ones as the exchange counts them, and no day of the calendar.
/// </remarks>
public sealed record ExchangeTicker(
    ExchangeCallOutcome Outcome,
    decimal? LastPrice,
    decimal? Change,
    decimal? ChangePercent,
    decimal? High,
    decimal? Low,
    decimal? BaseVolume,
    decimal? QuoteVolume,
    DateTimeOffset? ReadAt)
{
    public decimal? LastPrice { get; } = MarketReading.Value(Outcome, LastPrice, nameof(LastPrice));

    public decimal? Change { get; } = MarketReading.Value(Outcome, Change, nameof(Change));

    public decimal? ChangePercent { get; } = MarketReading.Value(Outcome, ChangePercent, nameof(ChangePercent));

    public decimal? High { get; } = MarketReading.Value(Outcome, High, nameof(High));

    public decimal? Low { get; } = MarketReading.Value(Outcome, Low, nameof(Low));

    public decimal? BaseVolume { get; } = MarketReading.Value(Outcome, BaseVolume, nameof(BaseVolume));

    public decimal? QuoteVolume { get; } = MarketReading.Value(Outcome, QuoteVolume, nameof(QuoteVolume));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);
}

/// <summary>What reading the symbols of a market gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="Symbols">
/// The symbols of the configuration file that the market has, in the order of the file, when the
/// read succeeded, and nothing otherwise. A symbol that is not among them is one that the market
/// does not have. A list is whole or it is none.
/// </param>
/// <param name="ReadAt">When the read was sent, by the clock of the service. It is there when the read succeeded.</param>
public sealed record ExchangeSymbols(ExchangeCallOutcome Outcome, IReadOnlyList<ExchangeSymbol> Symbols, DateTimeOffset? ReadAt)
{
    public IReadOnlyList<ExchangeSymbol> Symbols { get; } = Outcome == ExchangeCallOutcome.Succeeded || Symbols.Count == 0
        ? Symbols
        : throw new ArgumentException("A reading has symbols only when it succeeded.", nameof(Symbols));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);
}

/// <summary>A symbol on one market, with the rules that an order in it must keep.</summary>
/// <param name="Symbol">The exchange's name of the symbol, such as <c>BTCUSDT</c>.</param>
/// <param name="BaseAsset">The asset that is traded, such as <c>BTC</c>.</param>
/// <param name="QuoteAsset">The asset that it is priced in, such as <c>USDT</c>.</param>
/// <param name="Trading">Whether the exchange takes orders in it now.</param>
/// <param name="PriceStep">What a price must be a multiple of.</param>
/// <param name="QuantityStep">What a quantity must be a multiple of.</param>
/// <param name="MinQuantity">The least quantity of an order.</param>
/// <param name="MaxQuantity">The most quantity of an order.</param>
/// <param name="MinValue">The least value of an order: its price times its quantity, in the quote asset.</param>
/// <param name="StopOrders">
/// Whether the exchange takes a stop in it: an order that rests until the price reaches its
/// trigger, and is then placed at the market. It is what protects a position, so no position is
/// opened in a symbol that takes none (FR-RSK-7). A symbol that does not say is one that takes none.
/// </param>
/// <param name="PairOrders">
/// Whether the exchange takes the pair of a stop-loss and a take-profit in it, of which it ends
/// one when the other is triggered. It is what protects a position of the Spot market, so no
/// position is opened there in a symbol that takes none (FR-BIN-S2). The Futures market has no
/// such pair, and a symbol that does not say is one that takes none.
/// </param>
/// <param name="TakeProfitOrders">
/// Whether the exchange takes a take-profit in it as an order of its own: one that rests until
/// the price reaches its trigger on the side of a profit, and is then placed at the market. It
/// is what takes the profit of a position of the Futures market, beside its stop-loss, so no
/// position is opened there in a symbol that takes none (FR-BIN-F3). A symbol that does not say
/// is one that takes none.
/// </param>
public sealed record ExchangeSymbol(
    string Symbol,
    string BaseAsset,
    string QuoteAsset,
    bool Trading,
    decimal PriceStep,
    decimal QuantityStep,
    decimal MinQuantity,
    decimal MaxQuantity,
    decimal MinValue,
    bool StopOrders,
    bool PairOrders,
    bool TakeProfitOrders);

/// <summary>What reading the mark price of a symbol on the Futures market gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="MarkPrice">The mark price, which protective orders are triggered on (FR-BIN-F3).</param>
/// <param name="FundingRate">
/// The funding rate now, as a fraction: <c>0.0001</c> is 0.01 percent. Longs pay shorts when it
/// is above zero, and shorts pay longs when it is below.
/// </param>
/// <param name="NextFundingAt">When funding is next paid.</param>
/// <param name="ReadAt">When the read was sent, by the clock of the service.</param>
/// <param name="IndexPrice">
/// The index price: what the asset trades at on the spot markets that the exchange weighs, which
/// the mark price is held to. It is there when the exchange said one with a read that succeeded,
/// and never with a read that did not: nothing that places or protects an order goes by it, so
/// an answer without it is a mark price all the same.
/// </param>
/// <remarks>
/// The mark price, the funding rate, the time of the next funding, and the time of the read are
/// there when the read succeeded, and never otherwise.
/// </remarks>
public sealed record ExchangeMarkPrice(
    ExchangeCallOutcome Outcome,
    decimal? MarkPrice,
    decimal? FundingRate,
    DateTimeOffset? NextFundingAt,
    DateTimeOffset? ReadAt,
    decimal? IndexPrice = null)
{
    public decimal? MarkPrice { get; } = MarketReading.Value(Outcome, MarkPrice, nameof(MarkPrice));

    public decimal? FundingRate { get; } = MarketReading.Value(Outcome, FundingRate, nameof(FundingRate));

    public DateTimeOffset? NextFundingAt { get; } = MarketReading.Value(Outcome, NextFundingAt, nameof(NextFundingAt));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);

    public decimal? IndexPrice { get; } = Outcome == ExchangeCallOutcome.Succeeded || IndexPrice is null
        ? IndexPrice
        : throw new ArgumentException("A reading has what was read when it succeeded, and only then.", nameof(IndexPrice));
}

/// <summary>What reading the open interest of a symbol on the Futures market gave.</summary>
/// <param name="Outcome">How the read ended.</param>
/// <param name="OpenInterest">
/// The contracts that are open, in the base asset. It is there when the read succeeded, and
/// never otherwise.
/// </param>
/// <param name="ReadAt">When the read was sent, by the clock of the service. It is there when the read succeeded.</param>
public sealed record ExchangeOpenInterest(ExchangeCallOutcome Outcome, decimal? OpenInterest, DateTimeOffset? ReadAt)
{
    public decimal? OpenInterest { get; } = MarketReading.Value(Outcome, OpenInterest, nameof(OpenInterest));

    public DateTimeOffset? ReadAt { get; } = MarketReading.When(Outcome, ReadAt);
}

/// <summary>What every reading of market data keeps to: it holds what was read when it succeeded, and only then.</summary>
internal static class MarketReading
{
    public static T? Value<T>(ExchangeCallOutcome outcome, T? value, string name)
        where T : struct =>
        (outcome == ExchangeCallOutcome.Succeeded) == value.HasValue
            ? value
            : throw new ArgumentException("A reading has what was read when it succeeded, and only then.", name);

    public static DateTimeOffset? When(ExchangeCallOutcome outcome, DateTimeOffset? readAt) =>
        Value(outcome, readAt, "ReadAt");
}
