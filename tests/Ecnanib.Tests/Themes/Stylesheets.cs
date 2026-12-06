using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Animation;
using Ecnanib.Tests.Logging;

namespace Ecnanib.Tests.Themes;

/// <summary>
/// The stylesheets that a page names, as the application serves them, for the tests that hold
/// them to their rules: <see cref="ThemeStyleTests"/>, <see cref="MotionStyleTests"/>, and the
/// tests of what shows where the keyboard is and of what a stylesheet loads. None of them
/// drives a browser, so what is held are the rules as they are written.
/// </summary>
internal static partial class Stylesheets
{
    /// <summary>The stylesheet of the pages, as the application serves it.</summary>
    public static async Task<string> OfThePagesAsync() =>
        (await AllAsync()).Single(sheet => sheet.Styles.Contains(":root", StringComparison.Ordinal)).Styles;

    /// <summary>Every stylesheet that a page names, as the application serves it.</summary>
    public static async Task<IReadOnlyList<(string Name, string Styles)>> AllAsync()
    {
        // The application as it is, on the database that the tests share: a stylesheet is a
        // file, and nothing of it is stored.
        using var application = new LoggedApplication(LoggedApplication.Settings());
        using var client = application.CreateClient();

        var page = await client.PageAsync("/");
        var names = Stylesheet().Matches(page).Select(link => link.Groups[1].Value).ToList();

        // The stylesheet of the pages, and the one of the styles that are written beside a component.
        Assert.Equal(2, names.Count);

        var sheets = new List<(string, string)>();
        foreach (var name in names)
        {
            sheets.Add((name, await client.GetStringAsync(name, TestContext.Current.CancellationToken)));
        }

        return sheets;
    }

    /// <summary>A stylesheet without what it says about itself.</summary>
    public static string WithoutComments(string styles) => Comment().Replace(styles, string.Empty);

    /// <summary>A stylesheet without what it says about itself, and without the steps of its animations.</summary>
    public static string WithoutSteps(string styles) => Steps().Replace(WithoutComments(styles), string.Empty);

    /// <summary>The selector of the rule that a place in a stylesheet is in.</summary>
    public static string RuleOf(string styles, int index)
    {
        var opened = styles.LastIndexOf('{', index);
        var before = styles.LastIndexOfAny(['{', '}', ';'], opened - 1);

        return styles[(before + 1)..opened].Trim();
    }

    /// <summary>
    /// Every rule of a stylesheet, in the order that it is written in: its selectors as one
    /// line, and what it declares. A rule inside a condition, such as a width of the screen, is
    /// among them without its condition, and so is what declares a font. The steps of an
    /// animation are no rules.
    /// </summary>
    public static IReadOnlyList<(string Selectors, string Declarations)> RulesOf(string styles) =>
    [
        .. Rule().Matches(WithoutSteps(styles)).Select(rule => (Spaced(rule.Groups[1].Value), rule.Groups[2].Value.Trim())),
    ];

    /// <summary>
    /// Every selector of a stylesheet by itself, with what its rule declares: a rule for
    /// several selectors is there once for each.
    /// </summary>
    public static IReadOnlyList<(string Selector, string Declarations)> SelectorsOf(string styles) =>
    [
        .. RulesOf(styles).SelectMany(rule => rule.Selectors.Split(',').Select(selector => (selector.Trim(), rule.Declarations))),
    ];

    /// <summary>The steps of the animations of a stylesheet, by their names.</summary>
    public static IReadOnlyList<(string Name, string Steps)> StepsOf(string styles) =>
    [
        .. Steps().Matches(WithoutComments(styles)).Select(steps => (steps.Groups["name"].Value, steps.Groups["steps"].Value)),
    ];

    /// <summary>A selector with one space wherever the stylesheet has room.</summary>
    public static string Spaced(string selector) => Room().Replace(selector.Trim(), " ");

    [GeneratedRegex("<link rel=\"stylesheet\" href=\"([^\"]*)\"")]
    private static partial Regex Stylesheet();

    [GeneratedRegex(@"/\*.*?\*/", RegexOptions.Singleline)]
    private static partial Regex Comment();

    // A rule: its selectors, and what it declares. One that holds rules is not one itself.
    [GeneratedRegex(@"([^{}]+)\{([^{}]*)\}")]
    private static partial Regex Rule();

    // The steps of an animation: each a rule of its own inside it.
    [GeneratedRegex(@"@keyframes\s+(?<name>[\w-]+)\s*\{(?<steps>(?:[^{}]*\{[^{}]*\})*)\s*\}")]
    private static partial Regex Steps();

    [GeneratedRegex(@"\s+")]
    private static partial Regex Room();
}
