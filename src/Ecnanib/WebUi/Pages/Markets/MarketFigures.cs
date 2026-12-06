using Ecnanib.ExchangeGateway;
using Ecnanib.WebUi.Animation;

namespace Ecnanib.WebUi.Pages.Markets;

/// <summary>
/// How a figure of a market is written, in one place (NFR-USA-4): a price to the places that
/// its symbol is quoted in, how far it moved in a day, a volume, and a funding rate. The strip
/// of every page, the list of the markets, and the screen of an agent write them the same.
/// </summary>
public static class MarketFigures
{
    /// <summary>
    /// How many places the prices of a symbol are written with. A symbol is quoted in steps of
    /// a price, and what it last traded at, its high and its low of the day, and how far it
    /// moved are all a number of those steps: the most places that any of them needs is what
    /// the step has, so a price keeps its width as it moves.
    /// </summary>
    public static int Places(SymbolTicker ticker)
    {
        ArgumentNullException.ThrowIfNull(ticker);

        return Math.Max(
            Math.Max(Amounts.PlacesOf(ticker.LastPrice), Amounts.PlacesOf(ticker.Change)),
            Math.Max(Amounts.PlacesOf(ticker.High), Amounts.PlacesOf(ticker.Low)));
    }

    /// <summary>What a symbol last traded at.</summary>
    public static string Price(SymbolTicker ticker) => Price(ticker.LastPrice, Places(ticker));

    /// <summary>A price with a number of places.</summary>
    public static string Price(decimal price, int places) => Amounts.Number(price, places);

    /// <summary>
    /// A price as a figure that changes, which the script of what moves counts from its old
    /// value to its new one (FR-ANI-2): it says what <see cref="Price(decimal, int)"/> says.
    /// </summary>
    public static PageFigure PriceFigure(decimal price, int places) => Amounts.NumberFigure(price, places);

    /// <summary>
    /// How far a price moved in a day, in percent, with the arrow of its direction and without
    /// a sign: <c>▲ 1.24%</c>. The arrow says the direction, and so does the colour (FR-THM-5).
    /// </summary>
    public static string Moved(decimal percent) => $"{Amounts.Arrow(percent)}{Amounts.Number(Math.Abs(percent), 2)}%";

    /// <summary>That, with its sign as well, as a list says it: <c>▲ +1.24%</c>.</summary>
    public static string Change(decimal percent) => $"{Amounts.Arrow(percent)}{Amounts.Percent(percent)}";

    /// <summary>What was traded in a day, in the asset that the symbol is priced in, cut short: <c>1.24B</c>.</summary>
    public static string Volume(decimal quoteVolume) => Amounts.Short(quoteVolume);

    /// <summary>The funding rate of a perpetual contract, in percent, to four places: <c>0.0100%</c>.</summary>
    public static string Funding(decimal rate) => $"{Amounts.Number(rate * 100m, 4)}%";
}
