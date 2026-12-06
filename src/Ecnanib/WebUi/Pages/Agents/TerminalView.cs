using System.Globalization;
using System.Text.Json;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.WebUi.Pages.Markets;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>Which part of the market of an agent a part of its screen shows.</summary>
public enum TerminalPart
{
    /// <summary>The bar of the pair: its price, how far it moved, and the figures of its day.</summary>
    Pair,

    /// <summary>The chart of its candles, the order book, and the trades of the market.</summary>
    Term,
}

/// <summary>The market of an agent, as its screen hands it to the parts that follow it.</summary>
/// <param name="AgentId">The agent.</param>
/// <param name="Market">The market.</param>
/// <param name="Mode">The mode that the agent trades in: the figures are of that environment.</param>
/// <param name="Symbol">The symbol.</param>
/// <param name="Base">The asset that is bought and sold.</param>
/// <param name="Quote">The asset that it is priced in.</param>
/// <param name="Timeframe">The timeframe of the agent, which is the one of its candles.</param>
public sealed record TerminalMarketView(Guid AgentId, Market Market, TradingMode Mode, string Symbol, string Base, string Quote, Timeframe Timeframe);

/// <summary>The lines of an open position on the chart.</summary>
/// <param name="Long">Whether the position is long.</param>
/// <param name="Entry">What it was entered at.</param>
/// <param name="Stop">Its stop-loss, when one rests.</param>
/// <param name="Target">Its take-profit, when one rests.</param>
/// <param name="OpenedAt">When it was opened.</param>
public sealed record ChartLines(bool Long, decimal Entry, decimal? Stop, decimal? Target, DateTimeOffset OpenedAt);

/// <summary>The mark of a closed trade on the chart.</summary>
/// <param name="OpenedAt">When it was opened.</param>
/// <param name="Entry">What it was entered at.</param>
/// <param name="Long">Whether it was long.</param>
/// <param name="ClosedAt">When it was closed.</param>
/// <param name="Exit">What it was closed at.</param>
/// <param name="Won">Whether it made something, after its costs.</param>
public sealed record ChartMark(DateTimeOffset OpenedAt, decimal Entry, bool Long, DateTimeOffset ClosedAt, decimal Exit, bool Won);

/// <summary>
/// What the chart of an agent is handed, as the script of the charts reads it (charts.js): the
/// candles, the lines of the open position, and the marks of the closed trades, each as text.
/// The server works every figure out, and the script draws them: a moving average is what
/// <see cref="IAgentCharts"/> says, and nothing is computed in the browser.
/// </summary>
public static class ChartData
{
    /// <summary>
    /// The number of a candle on the count that the chart places its lines and marks by: how
    /// many candles of its timeframe began before it, since the beginning of the count of time.
    /// </summary>
    public static long NumberOf(DateTimeOffset at, Timeframe timeframe) => at.UtcTicks / timeframe.Length().Ticks;

    /// <summary>How many places the prices of a chart are written with: the most that any of its candles needs.</summary>
    public static int PlacesOf(IEnumerable<ChartCandle> candles) =>
        candles.Select(candle => candle.Candle).Aggregate(0, (most, candle) => Math.Max(
            most,
            Math.Max(
                Math.Max(Amounts.PlacesOf(candle.Open), Amounts.PlacesOf(candle.Close)),
                Math.Max(Amounts.PlacesOf(candle.High), Amounts.PlacesOf(candle.Low)))));

    /// <summary>A candle as the script reads it: its two times as the page writes them, and its figures.</summary>
    public static object[] Of(ChartCandle candle, Timeframe timeframe, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(candle);
        ArgumentNullException.ThrowIfNull(times);

        var of = candle.Candle;

        return
        [
            times.Short(of.OpenedAt, timeframe),
            times.At(of.OpenedAt),
            of.Open,
            of.High,
            of.Low,
            of.Close,
            of.Volume,
            candle.Ema20!,
            candle.Ema50!,
        ];
    }

    /// <summary>The closed candles of a chart, as text.</summary>
    public static string Candles(IEnumerable<ChartCandle> closed, Timeframe timeframe, PageTimes times) =>
        JsonSerializer.Serialize(closed.Select(candle => Of(candle, timeframe, times)));

    /// <summary>The candle that is forming, as text, or nothing.</summary>
    public static string? Live(ChartCandle? forming, Timeframe timeframe, PageTimes times) =>
        forming is null ? null : JsonSerializer.Serialize(Of(forming, timeframe, times));

    /// <summary>The lines of the open position, as text, or nothing.</summary>
    public static string? Lines(ChartLines? lines, Timeframe timeframe) =>
        lines is null
            ? null
            : JsonSerializer.Serialize(new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["side"] = lines.Long ? 1 : -1,
                ["entry"] = lines.Entry,
                ["stop"] = lines.Stop,
                ["target"] = lines.Target,
                ["from"] = NumberOf(lines.OpenedAt, timeframe),
            });

    /// <summary>The marks of the closed trades, as text.</summary>
    public static string Marks(IEnumerable<ChartMark> marks, Timeframe timeframe) =>
        JsonSerializer.Serialize(marks.Select(mark => new object[]
        {
            NumberOf(mark.OpenedAt, timeframe), mark.Entry, mark.Long ? 1 : -1, NumberOf(mark.ClosedAt, timeframe), mark.Exit, mark.Won,
        }));

    /// <summary>The names that the script writes beside what it draws, as text.</summary>
    public static string Names(IReadOnlyDictionary<string, string> names) => JsonSerializer.Serialize(names);

    /// <summary>A price of a chart or of an order book, to a number of places.</summary>
    public static string Price(decimal price, int places) => MarketFigures.Price(price, places);

    /// <summary>A figure as the script reads it.</summary>
    public static string Plain(long value) => value.ToString(CultureInfo.InvariantCulture);
}
