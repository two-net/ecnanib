using System.Text.Json;
using Ecnanib.Shared;

namespace Ecnanib.ExchangeGateway.Adapters.Binance;

/// <summary>
/// What Binance says on its market streams, in the words of the gateway. Each reads a message in
/// whole or not at all: it gives null for one that is not what Binance sends on the stream, and
/// the message is then left at that, with what was heard before it. See "Market streams" in
/// docs/exchange.md.
/// </summary>
/// <remarks>
/// <para>
/// Binance writes prices and quantities as text, so that no figure of them is lost, and they are
/// read as decimals, as the answers to the calls are. It writes a time as a count of
/// milliseconds. It names what a message is with <c>e</c>, and its symbol with <c>s</c>, but for
/// the order book of the Spot market, whose message says neither.
/// </para>
/// <para>
/// A message that names another symbol than the stream that it came on, or another kind, is no
/// message of that stream.
/// </para>
/// </remarks>
internal static class BinanceStreamAnswers
{
    /// <summary>
    /// What a message of a connection that names several streams holds: the name of the stream,
    /// and what the stream said. It is null for anything else that Binance says there, such as
    /// that the server is about to shut down.
    /// </summary>
    public static (string Stream, JsonElement Said)? Named(JsonElement message) =>
        message.ValueKind == JsonValueKind.Object
            && message.TryGetProperty("stream", out var stream)
            && stream.ValueKind == JsonValueKind.String
            && stream.GetString() is { Length: > 0 } name
            && message.TryGetProperty("data", out var said)
            && said.ValueKind == JsonValueKind.Object
                ? (name, said)
                : null;

    /// <summary>
    /// The statistics of a symbol over the last 24 hours, with when Binance said them: the price
    /// that it last traded at <c>c</c>, the change of the price <c>p</c> and the same in percent
    /// <c>P</c>, the highest <c>h</c> and the lowest price <c>l</c>, and how much was traded, in
    /// the asset that is traded <c>v</c> and in the one that the symbol is priced in <c>q</c>.
    /// </summary>
    public static (BinanceTicker Ticker, DateTimeOffset At)? Ticker(JsonElement said, string symbol) =>
        Is(said, "24hrTicker", symbol)
            && Amount(said, "c") is { } lastPrice
            && lastPrice > 0
            && Amount(said, "p", signed: true) is { } change
            && Amount(said, "P", signed: true) is { } changePercent
            && Amount(said, "h") is { } high
            && Amount(said, "l") is { } low
            && Amount(said, "v") is { } baseVolume
            && Amount(said, "q") is { } quoteVolume
            && Moment(said, "E") is { } at
                ? (new BinanceTicker(lastPrice, change, changePercent, high, low, baseVolume, quoteVolume), at)
                : null;

    /// <summary>
    /// What the Futures market adds to the statistics of a symbol: the mark price <c>p</c>, the
    /// index price <c>i</c>, the funding rate <c>r</c>, which can be below zero, and the time of
    /// the next funding <c>T</c>, with when Binance said them.
    /// </summary>
    public static FuturesTicker? MarkPrice(JsonElement said, string symbol) =>
        Is(said, "markPriceUpdate", symbol)
            && Amount(said, "p") is { } markPrice
            && markPrice > 0
            && Amount(said, "i") is { } indexPrice
            && indexPrice > 0
            && Amount(said, "r", signed: true) is { } fundingRate
            && Moment(said, "T") is { } nextFundingAt
            && Moment(said, "E") is { } at
                ? new FuturesTicker(markPrice, indexPrice, fundingRate, nextFundingAt, at)
                : null;

    /// <summary>
    /// The candle that a message is of, and whether it has closed: inside <c>k</c>, when the
    /// candle began <c>t</c>, its last millisecond <c>T</c>, its first <c>o</c>, highest
    /// <c>h</c>, lowest <c>l</c>, and last price <c>c</c>, its volume <c>v</c>, and whether it
    /// is closed <c>x</c>. A candle ends a millisecond after its last one, as a candle of a call
    /// does.
    /// </summary>
    public static (ExchangeCandle Candle, bool Closed)? Candle(JsonElement said, string symbol) =>
        Is(said, "kline", symbol)
            && said.TryGetProperty("k", out var candle)
            && candle.ValueKind == JsonValueKind.Object
            && Moment(candle, "t") is { } opened
            && Moment(candle, "T") is { } last
            && last >= opened
            && Amount(candle, "o") is { } open
            && Amount(candle, "h") is { } high
            && Amount(candle, "l") is { } low
            && Amount(candle, "c") is { } close
            && Amount(candle, "v") is { } volume
            && candle.TryGetProperty("x", out var closed)
            && closed.ValueKind is JsonValueKind.True or JsonValueKind.False
                ? (new ExchangeCandle(opened, last.AddMilliseconds(1), open, high, low, close, volume), closed.ValueKind == JsonValueKind.True)
                : null;

    /// <summary>
    /// The top of an order book: the bids and the asks, each a list of a price and how much
    /// rests there. The Spot market names them <c>bids</c> and <c>asks</c>, and says no time. The
    /// Futures market names them <c>b</c> and <c>a</c>, and says when with <c>E</c>. They are
    /// given best first, whatever order they came in, and a price at which nothing rests is no
    /// level.
    /// </summary>
    /// <param name="said">What the stream said.</param>
    /// <param name="market">The market of the stream, which says how its message is written.</param>
    /// <param name="symbol">The symbol of the stream, which a message of the Futures market must name.</param>
    /// <param name="heardAt">When it was heard, by the clock of the service, for a message that says no time.</param>
    public static MarketDepth? Depth(JsonElement said, Market market, string symbol, DateTimeOffset heardAt)
    {
        var futures = market == Market.Futures;

        if (futures && !Is(said, "depthUpdate", symbol))
        {
            return null;
        }

        if (Levels(said, futures ? "b" : "bids") is not { } bids || Levels(said, futures ? "a" : "asks") is not { } asks)
        {
            return null;
        }

        DateTimeOffset at;

        if (!futures)
        {
            at = heardAt;
        }
        else if (Moment(said, "E") is { } saidAt)
        {
            at = saidAt;
        }
        else
        {
            return null;
        }

        return new MarketDepth(
            [.. bids.OrderByDescending(level => level.Price)],
            [.. asks.OrderBy(level => level.Price)],
            at);
    }

    /// <summary>
    /// A trade of the market: the numbers of its first <c>f</c> and its last execution <c>l</c>,
    /// its price <c>p</c>, how much was traded <c>q</c>, when <c>T</c>, and whether the buyer
    /// was the one whose order rested <c>m</c>, which is when the seller took.
    /// </summary>
    public static MarketTrade? Trade(JsonElement said, string symbol) =>
        Is(said, "aggTrade", symbol)
            && Count(said, "f") is { } first
            && Count(said, "l") is { } last
            && last >= first
            && Amount(said, "p") is { } price
            && price > 0
            && Amount(said, "q") is { } quantity
            && quantity > 0
            && Moment(said, "T") is { } at
            && said.TryGetProperty("m", out var buyerRested)
            && buyerRested.ValueKind is JsonValueKind.True or JsonValueKind.False
                ? new MarketTrade(first, last, price, quantity, at, BuyerIsTaker: buyerRested.ValueKind == JsonValueKind.False)
                : null;

    /// <summary>Whether a message is of a kind, and of a symbol.</summary>
    private static bool Is(JsonElement said, string kind, string symbol) =>
        said.TryGetProperty("e", out var named)
        && named.ValueKind == JsonValueKind.String
        && named.ValueEquals(kind)
        && said.TryGetProperty("s", out var of)
        && of.ValueKind == JsonValueKind.String
        && of.ValueEquals(symbol);

    /// <summary>The levels of one side of an order book, or null when the side is not a list of levels that read.</summary>
    private static List<DepthLevel>? Levels(JsonElement said, string name)
    {
        if (!said.TryGetProperty(name, out var side) || side.ValueKind != JsonValueKind.Array)
        {
            return null;
        }

        var levels = new List<DepthLevel>(side.GetArrayLength());

        foreach (var level in side.EnumerateArray())
        {
            if (level.ValueKind != JsonValueKind.Array
                || level.GetArrayLength() < 2
                || BinanceMarketAnswers.Amount(level[0]) is not { } price
                || price <= 0
                || BinanceMarketAnswers.Amount(level[1]) is not { } quantity)
            {
                return null;
            }

            if (quantity > 0)
            {
                levels.Add(new DepthLevel(price, quantity));
            }
        }

        return levels;
    }

    private static decimal? Amount(JsonElement said, string name, bool signed = false) =>
        said.TryGetProperty(name, out var value) ? BinanceMarketAnswers.Amount(value, signed) : null;

    private static DateTimeOffset? Moment(JsonElement said, string name) =>
        said.TryGetProperty(name, out var value) ? BinanceMarketAnswers.Moment(value) : null;

    /// <summary>A number that Binance counts something with, such as the number of an execution, or null when it is none.</summary>
    private static long? Count(JsonElement said, string name) =>
        said.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.Number && value.TryGetInt64(out var count) && count >= 0
            ? count
            : null;
}
