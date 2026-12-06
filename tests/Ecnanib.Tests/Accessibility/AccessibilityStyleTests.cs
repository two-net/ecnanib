using System.Globalization;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Themes;

namespace Ecnanib.Tests.Accessibility;

/// <summary>
/// The UI is fully operable by keyboard (NFR-USA-1), which takes that whoever uses a keyboard
/// sees where they are: what has the focus is outlined, in a colour that reads on what a
/// control stands on in either theme (WCAG 2.4.7, 1.4.11). These tests hold the stylesheets to
/// that, and to the exceptions of <see cref="AccessibilityStyleRules"/>. See
/// docs/accessibility.md and "Colours" in docs/themes.md.
/// </summary>
/// <remarks>
/// What is held are the rules of the stylesheets as they are written, and as the application
/// serves them, with the contrast that the colours of the themes have: that a control which
/// has the focus is drawn with its outline is seen by the run that drives a browser.
/// </remarks>
public partial class AccessibilityStyleTests
{
    [Fact]
    public async Task What_has_the_focus_of_the_keyboard_is_outlined_in_the_accent()
    {
        var focused = (await RulesAsync()).Where(rule => rule.Selector == ":focus-visible").ToList();

        Assert.True(
            focused.Count > 0,
            "No rule of the stylesheets is for :focus-visible alone, so what has the focus of the keyboard is drawn as each " +
            $"browser draws it, which need not read on a page. Give :focus-visible an outline of 2px solid var({AccessibilityStyleRules.Outline}).");

        var outline = focused.Select(rule => Outline().Match(rule.Declarations)).LastOrDefault(outline => outline.Success);

        Assert.True(
            outline is not null,
            $"The rule for :focus-visible sets no outline. Give it an outline of 2px solid var({AccessibilityStyleRules.Outline}).");

        AssertShows(":focus-visible", outline.Groups[1].Value);
    }

    [Fact]
    public async Task Every_outline_that_a_rule_draws_is_as_wide_and_in_the_same_colour()
    {
        // A rule for one control that drew its own outline thinner, or in another colour, would
        // be held by nothing: so each that draws one draws it as the rule for everything does.
        var drawn = (await RulesAsync())
            .Select(rule => (rule.Selector, Outline: Outline().Match(rule.Declarations)))
            .Where(rule => rule.Outline.Success && !NoOutline().IsMatch(rule.Outline.Value))
            .ToList();

        Assert.NotEmpty(drawn);
        Assert.All(drawn, rule => AssertShows(rule.Selector, rule.Outline.Groups[1].Value));
    }

    [Fact]
    public async Task The_outline_reads_on_what_a_control_stands_on_in_both_themes()
    {
        var colours = await ThemeColours.OfThePagesAsync();

        // The list holds something, so the loop looks at something.
        Assert.NotEmpty(AccessibilityStyleRules.Surfaces);

        foreach (var (theme, values) in colours.Both)
        {
            var outline = ThemeColours.ColourOf(values, AccessibilityStyleRules.Outline);

            foreach (var (surface, what) in AccessibilityStyleRules.Surfaces)
            {
                Assert.False(string.IsNullOrWhiteSpace(what), $"{surface} does not say what it is.");

                var contrast = Colours.Contrast(outline, ThemeColours.ColourOf(values, surface));

                Assert.True(
                    contrast >= AccessibilityStyleRules.ForWhatIsDrawn,
                    string.Create(
                        CultureInfo.InvariantCulture,
                        $"The outline of the focus is {AccessibilityStyleRules.Outline} ({outline}) on {surface} on a {theme} page, with a contrast of " +
                        $"{contrast:0.##} to 1. What shows where the keyboard is takes {AccessibilityStyleRules.ForWhatIsDrawn} to 1 (WCAG 1.4.11)."));
            }
        }
    }

    [Fact]
    public async Task An_outline_is_taken_away_only_where_the_list_says()
    {
        var taken = (await RulesAsync())
            .Where(rule => NoOutline().IsMatch(rule.Declarations))
            .Select(rule => rule.Selector)
            .ToHashSet(StringComparer.Ordinal);

        var unlisted = taken
            .Where(selector => !AccessibilityStyleRules.WithoutOutline.ContainsKey(selector))
            .Order(StringComparer.Ordinal)
            .Select(selector =>
                $"A stylesheet takes the outline away from {selector}, so nothing shows that it has the focus of the keyboard. " +
                $"Leave it its outline, or list the selector in {nameof(AccessibilityStyleRules)}.{nameof(AccessibilityStyleRules.WithoutOutline)} with why.");

        var stale = AccessibilityStyleRules.WithoutOutline.Keys
            .Where(selector => !taken.Contains(selector))
            .Select(selector =>
                $"{nameof(AccessibilityStyleRules)}.{nameof(AccessibilityStyleRules.WithoutOutline)} lists {selector}, and no rule of the " +
                "stylesheets takes its outline away any more. Remove the entry.");

        var wrong = unlisted.Concat(stale).ToList();

        Assert.True(wrong.Count == 0, string.Join(Environment.NewLine, wrong));
        Assert.All(AccessibilityStyleRules.WithoutOutline, listed => Assert.False(
            string.IsNullOrWhiteSpace(listed.Value), $"{listed.Key} is listed as without an outline without a word of why."));
    }

    [Fact]
    public async Task A_control_that_is_stripped_of_its_look_is_given_its_outline_back()
    {
        var rules = await RulesAsync();

        // A rule that takes everything of the browser's look from a control takes its outline
        // with it, also the one of the rule for everything. So such a control has a rule of its
        // own for when it has the focus of the keyboard.
        var stripped = rules.Where(rule => Regex.IsMatch(rule.Declarations, @"(?<![-\w])all:\s*(?:unset|initial|revert)")).ToList();

        Assert.All(stripped, control => Assert.True(
            rules.Any(rule => rule.Selector == $"{control.Selector}:focus-visible"
                && Outline().Match(rule.Declarations) is { Success: true } outline
                && !NoOutline().IsMatch(outline.Value)),
            $"{control.Selector} is stripped of all its look, its outline too. Give {control.Selector}:focus-visible an outline of " +
            $"2px solid var({AccessibilityStyleRules.Outline})."));
    }

    /// <summary>Asserts that an outline is a solid line of the least width or more, in the colour of the list.</summary>
    private static void AssertShows(string selector, string outline)
    {
        var parts = outline.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        var width = parts.Select(part => Pixels().Match(part)).FirstOrDefault(pixels => pixels.Success);

        Assert.True(
            width is not null
                && double.Parse(width.Groups[1].Value, CultureInfo.InvariantCulture) >= AccessibilityStyleRules.LeastWidth
                && parts.Contains("solid", StringComparer.OrdinalIgnoreCase),
            $"The outline of {selector} is \"{outline.Trim()}\". Make it a solid line of 2px or more, so that it shows around every control.");

        // A colour of the themes, which has a value for a light page and one for a dark one:
        // the test of the contrast computes both.
        Assert.True(
            parts.Contains($"var({AccessibilityStyleRules.Outline})", StringComparer.Ordinal),
            $"The outline of {selector} is \"{outline.Trim()}\", in a colour that no test says the contrast of. Draw it in " +
            $"var({AccessibilityStyleRules.Outline}), which reads on what a control stands on in either theme.");
    }

    /// <summary>
    /// Every rule of the stylesheets that a page names, as the application serves them: each
    /// selector of a rule with what the rule declares. A rule inside a condition, such as a
    /// width of the screen, is among them, without its condition.
    /// </summary>
    private static async Task<IReadOnlyList<(string Selector, string Declarations)>> RulesAsync()
    {
        var rules = new List<(string, string)>();

        foreach (var (_, styles) in await Stylesheets.AllAsync())
        {
            // Without the mark that the styles beside a component carry, which is new with every build.
            rules.AddRange(Stylesheets.SelectorsOf(styles).Select(rule => (Stylesheets.Spaced(Scope().Replace(rule.Selector, string.Empty)), rule.Declarations)));
        }

        return rules;
    }

    [GeneratedRegex(@"\[b-[a-z0-9]+\]")]
    private static partial Regex Scope();

    // The outline that a rule declares, whole.
    [GeneratedRegex(@"(?<![-\w])outline\s*:\s*([^;}]+)", RegexOptions.IgnoreCase)]
    private static partial Regex Outline();

    [GeneratedRegex(@"^(\d+(?:\.\d+)?)px$", RegexOptions.IgnoreCase)]
    private static partial Regex Pixels();

    // An outline that is none, or as wide as nothing.
    [GeneratedRegex(@"(?<![-\w])outline(?:-style|-width)?\s*:\s*(?:none|0(?:px|rem|em)?)\s*(?:!important\s*)?(?:;|$)", RegexOptions.IgnoreCase)]
    private static partial Regex NoOutline();
}
