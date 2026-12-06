using System.Globalization;
using System.Text.RegularExpressions;

namespace Ecnanib.Tests.Themes;

/// <summary>
/// What the tests of the stylesheets measure colours by: the contrast of two colours as WCAG
/// 2.1 defines it, and what a colour looks like where only a share of it is there.
/// <see cref="ThemeStyleTests"/> holds the text of the themes to it, and
/// <c>AccessibilityStyleTests</c> what shows where the keyboard is. A colour is written as
/// <c>#rrggbb</c>, in either case of its letters.
/// </summary>
internal static class Colours
{
    /// <summary>The contrast of two colours as WCAG 2.1 defines it, from 1 to 21.</summary>
    public static double Contrast(string one, string other)
    {
        var (lighter, darker) = (Math.Max(Luminance(one), Luminance(other)), Math.Min(Luminance(one), Luminance(other)));

        return (lighter + 0.05) / (darker + 0.05);
    }

    /// <summary>The relative luminance of a colour that is written as <c>#rrggbb</c>.</summary>
    public static double Luminance(string colour)
    {
        double Part(int at)
        {
            var value = PartOf(colour, at) / 255.0;

            return value <= 0.04045 ? value / 12.92 : Math.Pow((value + 0.055) / 1.055, 2.4);
        }

        return (0.2126 * Part(1)) + (0.7152 * Part(3)) + (0.0722 * Part(5));
    }

    /// <summary>
    /// What a colour looks like on another when only a share of it is there, and the other shows
    /// through the rest: text of an <c>opacity</c> of 0.75 on its background, for a share of
    /// 0.75, and the colour that <c>color-mix(in srgb, one 22%, other)</c> is, for a share of 0.22.
    /// </summary>
    /// <param name="colour">The colour of which a share is there.</param>
    /// <param name="share">How much of it is there, from 0 to 1.</param>
    /// <param name="under">The colour that shows through the rest.</param>
    public static string Over(string colour, double share, string under)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(share, 0);
        ArgumentOutOfRangeException.ThrowIfGreaterThan(share, 1);

        // Each part is that much of the colour, and the rest of what is under it.
        int Part(int at) => (int)Math.Round((PartOf(colour, at) * share) + (PartOf(under, at) * (1 - share)), MidpointRounding.AwayFromZero);

        return string.Create(CultureInfo.InvariantCulture, $"#{Part(1):x2}{Part(3):x2}{Part(5):x2}");
    }

    /// <summary>One of the three parts of a colour, from 0 to 255: the one that is written at a place of it.</summary>
    private static int PartOf(string colour, int at) =>
        int.Parse(colour.AsSpan(at, 2), NumberStyles.HexNumber, CultureInfo.InvariantCulture);
}

/// <summary>
/// The colours of the two themes, as the stylesheet of the pages names them: each name of
/// <c>:root</c> with its value on a light page, and with its value on a dark one. See
/// docs/themes.md.
/// </summary>
/// <param name="Light">The values of a light page, by their names.</param>
/// <param name="Dark">The values of a dark page, by the same names.</param>
internal sealed partial record ThemeColours(IReadOnlyDictionary<string, string> Light, IReadOnlyDictionary<string, string> Dark)
{
    /// <summary>The selector of the rule that gives a page its light colours: every page, until another rule says otherwise.</summary>
    public const string LightRule = ":root";

    /// <summary>The selector of the rule that gives a page its dark colours because its first element says so.</summary>
    public const string DarkRule = ":root[data-theme=\"dark\"]";

    /// <summary>The two themes, each with its name and its values.</summary>
    public IEnumerable<(string Theme, IReadOnlyDictionary<string, string> Values)> Both => [("light", Light), ("dark", Dark)];

    /// <summary>The colours of the themes, as the stylesheet of the pages that the application serves gives them.</summary>
    public static async Task<ThemeColours> OfThePagesAsync() => Of(await Stylesheets.OfThePagesAsync());

    /// <summary>The colours of the themes that a stylesheet gives.</summary>
    public static ThemeColours Of(string styles)
    {
        var rules = Stylesheets.RulesOf(styles);

        // Of the rules for the first element of a page, the one of each theme is the one that
        // names the colour of the page.
        var light = Assert.Single(rules, rule => rule.Selectors == LightRule && Named(rule.Declarations).ContainsKey("--page"));
        var dark = Assert.Single(rules, rule => rule.Selectors == DarkRule && Named(rule.Declarations).ContainsKey("--page"));

        return new ThemeColours(Named(light.Declarations), Named(dark.Declarations));
    }

    /// <summary>What a rule gives each name that it declares.</summary>
    public static IReadOnlyDictionary<string, string> Named(string declarations) =>
        Name().Matches(declarations).ToDictionary(named => named.Groups[1].Value, named => named.Groups[2].Value.Trim(), StringComparer.Ordinal);

    /// <summary>The names that the rules of a stylesheet, or of a part of one, give a value.</summary>
    public static IReadOnlyList<string> NamesGivenIn(string styles) =>
        [.. Name().Matches(styles).Select(named => named.Groups[1].Value).Distinct(StringComparer.Ordinal)];

    /// <summary>The colour of a name in a theme, which is one that is written as <c>#rrggbb</c>.</summary>
    public static string ColourOf(IReadOnlyDictionary<string, string> values, string name)
    {
        Assert.True(values.TryGetValue(name, out var colour), $"The themes have no colour {name}.");
        Assert.True(Hex().IsMatch(colour), $"{name} is {colour}, which is not written as #rrggbb, so its contrast cannot be said.");

        return colour;
    }

    // A name that a rule declares, with its value. A name that a value only reads stands
    // inside var( ), and has no colon after it.
    [GeneratedRegex(@"(?<![\w-])(--[a-z0-9-]+)\s*:\s*([^;}]*)")]
    private static partial Regex Name();

    [GeneratedRegex("^#[0-9a-fA-F]{6}$")]
    private static partial Regex Hex();
}
