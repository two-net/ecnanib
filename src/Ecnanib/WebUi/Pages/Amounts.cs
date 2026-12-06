using System.Globalization;
using Ecnanib.WebUi.Animation;

namespace Ecnanib.WebUi.Pages;

/// <summary>
/// How the pages of the terminal write a figure, in one place: an amount of money, a price, a
/// quantity, a share, and a result in R. Digits are grouped in threes, a figure has a fixed
/// number of places so that a column of them lines up, and a loss carries a minus sign that is
/// as wide as a plus sign. A profit and a loss are told apart by their sign and by an arrow, as
/// well as by their colour (FR-THM-5). Signs and digits are no words: what a figure is, the page
/// says beside it (NFR-USA-4). See docs/layout.md.
/// </summary>
public static class Amounts
{
    /// <summary>The minus sign of a figure: the sign of arithmetic, which is as wide as a plus sign, and no hyphen.</summary>
    public const string Minus = "−";

    // The assets that are a dollar each, by what they are for: an amount in one of them is
    // written with the dollar sign, as the reference design writes it.
    private static readonly HashSet<string> Dollars = new(StringComparer.OrdinalIgnoreCase) { "USDT", "USDC", "FDUSD", "BUSD", "TUSD", "USD" };

    /// <summary>A figure with its digits grouped and a fixed number of places: <c>1,234.50</c>, and <c>−1,234.50</c> for a loss.</summary>
    /// <param name="value">The figure.</param>
    /// <param name="places">How many places after the point.</param>
    public static string Number(decimal value, int places = 2) =>
        (value < 0m ? Minus : string.Empty) + Math.Abs(value).ToString("N" + Places(places), CultureInfo.InvariantCulture);

    /// <summary>A figure that says its sign also when it is a gain: <c>+1.24</c>, <c>−0.30</c>, and <c>0.00</c> for neither.</summary>
    public static string Signed(decimal value, int places = 2) => (value > 0m ? "+" : string.Empty) + Number(value, places);

    /// <summary>
    /// An amount of an asset: <c>$1,234.50</c> in an asset that is a dollar each, and
    /// <c>0.513 ETH</c> in any other, which is named by its code.
    /// </summary>
    /// <param name="value">The amount.</param>
    /// <param name="asset">The asset that it is in.</param>
    /// <param name="places">How many places after the point.</param>
    public static string Money(decimal value, string asset, int places = 2) =>
        IsDollar(asset)
            ? (value < 0m ? Minus : string.Empty) + "$" + Math.Abs(value).ToString("N" + Places(places), CultureInfo.InvariantCulture)
            : $"{Number(value, places)} {asset}";

    /// <summary>An amount that says its sign also when it is a gain: <c>+$6.50</c>, <c>−$263.96</c>.</summary>
    public static string SignedMoney(decimal value, string asset, int places = 2) => (value > 0m ? "+" : string.Empty) + Money(value, asset, places);

    /// <summary>
    /// An amount of an asset as a figure that changes, which the script of what moves counts
    /// from its old value to its new one (FR-ANI-2). It says what <see cref="Money"/> says, to
    /// the character, or <see cref="SignedMoney"/> where a gain says its sign: the digits are
    /// set apart from the signs before them and the code after them.
    /// </summary>
    /// <param name="value">The amount.</param>
    /// <param name="asset">The asset that it is in.</param>
    /// <param name="signed">Whether a gain says its sign.</param>
    /// <param name="places">How many places after the point.</param>
    public static PageFigure MoneyFigure(decimal value, string asset, bool signed = false, int places = 2)
    {
        var sign = value < 0m ? Minus : signed && value > 0m ? "+" : string.Empty;
        var digits = Math.Abs(value).ToString("N" + Places(places), CultureInfo.InvariantCulture);

        return IsDollar(asset)
            ? PageFigure.Of(digits, before: sign + "$", isLoss: value < 0m)
            : PageFigure.Of(digits, before: sign, after: $" {asset}", isLoss: value < 0m);
    }

    /// <summary>A figure without a unit as one that changes, as a price is: it says what <see cref="Number"/> says, to the character.</summary>
    public static PageFigure NumberFigure(decimal value, int places = 2) =>
        PageFigure.Of(
            Math.Abs(value).ToString("N" + Places(places), CultureInfo.InvariantCulture),
            before: value < 0m ? Minus : string.Empty,
            isLoss: value < 0m);

    /// <summary>What stands before the digits of an amount of an asset, for a chart that writes amounts itself: the dollar sign, or nothing.</summary>
    public static string Before(string asset) => IsDollar(asset) ? "$" : string.Empty;

    /// <summary>What stands after the digits of such an amount: nothing, or a blank and the code of the asset.</summary>
    public static string After(string asset) => IsDollar(asset) ? string.Empty : $" {asset}";

    /// <summary>A share with its sign: <c>+1.24%</c>, <c>−5.3%</c>.</summary>
    public static string Percent(decimal value, int places = 2) => Signed(value, places) + "%";

    /// <summary>A share without a sign, as a level is said: <c>6.0%</c>.</summary>
    public static string Share(decimal value, int places = 1) => Number(value, places) + "%";

    /// <summary>A result as a multiple of what was risked, with its sign: <c>+0.52R</c>, <c>−1.00R</c>.</summary>
    public static string InR(decimal value) => Signed(value, 2) + "R";

    /// <summary>A leverage: <c>5x</c>.</summary>
    public static string Times(int leverage) => leverage.ToString(CultureInfo.InvariantCulture) + "x";

    /// <summary>A whole number with its digits grouped: <c>1,234</c>.</summary>
    public static string Count(long value) => value.ToString("N0", CultureInfo.InvariantCulture);

    /// <summary>
    /// A large figure cut short, as a volume is said: <c>9.64B</c>, <c>129.6M</c>, <c>37.8K</c>,
    /// and the figure itself below ten thousand.
    /// </summary>
    public static string Short(decimal value)
    {
        var size = Math.Abs(value);

        return size switch
        {
            >= 1_000_000_000m => Number(value / 1_000_000_000m, 2) + "B",
            >= 1_000_000m => Number(value / 1_000_000m, 2) + "M",
            >= 10_000m => Number(value / 1_000m, 1) + "K",
            >= 100m => Number(value, 0),
            _ => Number(value, 2),
        };
    }

    /// <summary>
    /// The arrow that stands before a figure which rose or fell, with the blank after it:
    /// up for a gain, down for a loss, and nothing for neither. It tells the two apart without
    /// a colour (FR-THM-5).
    /// </summary>
    public static string Arrow(decimal value) => value > 0m ? "▲ " : value < 0m ? "▼ " : string.Empty;

    /// <summary>The name that the stylesheet knows a gain and a loss by: <c>up</c>, <c>dn</c>, or none for neither.</summary>
    public static string? ClassOf(decimal value) => value > 0m ? "up" : value < 0m ? "dn" : null;

    /// <summary>How many places a figure is written with that has a step: the places of the step, as <c>0.001</c> has three.</summary>
    public static int PlacesOf(decimal step)
    {
        // The scale of a decimal is how many places it was written with: trailing zeros are cut first.
        var cut = step == 0m ? 0m : step / 1.000000000000000000000000000000m;

        return Math.Clamp((decimal.GetBits(cut)[3] >> 16) & 0xFF, 0, 8);
    }

    /// <summary>
    /// A figure as a script reads it: with a point, no grouping, and no zeros after its last
    /// place, so that one amount is written one way however it was computed. A chart is handed
    /// its figures so, and so is what tells a figure that changed from one that did not.
    /// </summary>
    public static string Plain(decimal value) => value.ToString("0.############################", CultureInfo.InvariantCulture);

    /// <summary>
    /// A price or a quantity with its digits grouped, to the places that it has and no more:
    /// <c>100,000</c>, <c>0.513</c>. For a figure that stands alone, where no column holds it to
    /// a number of places.
    /// </summary>
    public static string Natural(decimal value) => Number(value, PlacesOf(value));

    private static bool IsDollar(string asset) => Dollars.Contains(asset);

    private static string Places(int places) => Math.Clamp(places, 0, 8).ToString(CultureInfo.InvariantCulture);
}
