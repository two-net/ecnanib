using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Scripts;

namespace Ecnanib.Tests.Themes;

/// <summary>
/// The look of the pages is the one of the reference design, and its colours are the
/// reference's, in a light theme and in a dark one. System follows the device's color-scheme
/// preference and switches live when that preference changes (FR-THM-2), and every screen
/// works in both themes, with text contrast meeting WCAG 2.1 AA (FR-THM-5). These tests hold
/// the stylesheets to what that rests on: that the stylesheet of the pages holds the
/// reference as it is, but for one colour; that a page is light, dark, or as the device is set
/// by what its first element says, and the device is asked nowhere else; that text reads on
/// what it is written on, in both themes, as <see cref="ThemeRules"/> lists it; and that what
/// the application added writes no colour of its own. See docs/themes.md.
/// </summary>
/// <remarks>
/// None of these tests drives a browser: that a page looks right in a theme is seen by hand,
/// as docs/themes.md says, and the contrast of what every screen shows is measured in one by
/// <c>AccessibilityBrowserTests</c>, when a run is told to. What is held here are the rules of
/// the stylesheets, as the application serves them, and the contrast that their colours have.
/// </remarks>
public partial class ThemeStyleTests
{
    // What a rule asks a device that is set to dark.
    private const string DeviceIsDark = "prefers-color-scheme";

    // The rule that gives a page its dark colours where it says nothing and its device is set
    // to dark: a page that says "light" is none of these.
    private const string UnlessLight = ":root:not([data-theme=\"light\"])";

    [Fact]
    public async Task The_stylesheet_of_the_pages_holds_the_reference_design_line_for_line_but_for_one_colour()
    {
        var reference = Reference();
        var served = Lines(await Stylesheets.OfThePagesAsync());

        // The reference is kept as it was taken: the colour that the pages have another value
        // for is there twice, once for each rule that gives a light page its colours.
        var theirs = $"{ThemeRules.Changed}:{ThemeRules.OfTheReference};";
        var ours = $"{ThemeRules.Changed}:{ThemeRules.OfThePages};";
        var changed = reference.Where(line => line.Contains(theirs, StringComparison.Ordinal)).ToList();

        Assert.Equal(ThemeRules.LightRules.Count, changed.Count);
        Assert.All(changed, line => Assert.True(IsOfALightPage(line), Shown(line)));
        Assert.DoesNotContain(ours, string.Join('\n', reference), StringComparison.Ordinal);

        // What the pages are to have: every line of it, with that one value in those two lines.
        var expected = reference
            .Select(line => IsOfALightPage(line) ? line.Replace(theirs, ours, StringComparison.Ordinal) : line)
            .ToList();

        // It stands in the stylesheet as one piece, in its order, with nothing between two of
        // its lines: what the application adds comes before it and after it.
        var starts = Enumerable.Range(0, served.Count).Where(at => served[at] == expected[0]).ToList();

        Assert.True(starts.Count == 1, $"The first line of the reference is in the stylesheet of the pages {starts.Count} times.");
        Assert.True(
            starts[0] + expected.Count <= served.Count,
            "The stylesheet of the pages ends before the reference does.");

        for (var at = 0; at < expected.Count; at++)
        {
            Assert.True(
                served[starts[0] + at] == expected[at],
                $"Line {starts[0] + at + 1} of the stylesheet of the pages is not line {at + 1} of the reference:{Environment.NewLine}" +
                $"{Shown(served[starts[0] + at])}{Environment.NewLine}and the reference has:{Environment.NewLine}{Shown(expected[at])}{Environment.NewLine}" +
                "The stylesheet holds the reference as it is. What a page needs besides goes after it, under \"Beyond the reference\".");
        }

        // And the two lines are there with the value of the pages.
        Assert.Equal(ThemeRules.LightRules.Count, served.Count(line => line.Contains(ours, StringComparison.Ordinal)));
        Assert.DoesNotContain(served, line => line.Contains(theirs, StringComparison.Ordinal));
    }

    [Fact]
    public async Task A_page_is_light_dark_or_as_the_device_is_set_by_what_its_first_element_says()
    {
        var styles = Stylesheets.WithoutComments(await Stylesheets.OfThePagesAsync());
        var rules = Stylesheets.RulesOf(styles);

        // A page has the light colours, until another rule says otherwise.
        var light = Assert.Single(rules, rule => rule.Selectors == ThemeColours.LightRule && Gives(rule.Declarations, "--page"));

        // A page that says nothing has the dark ones on a device that is set to dark, and the
        // browser changes them when the setting of the device changes while the page is open.
        // A page that says "light" is not among those: so the theme that a user chose holds
        // on a device that is set to the other.
        var device = Assert.Single(ForADarkDevice().Matches(styles));

        Assert.Equal(UnlessLight, Stylesheets.Spaced(device.Groups["selector"].Value));

        // A page that says "dark" has the dark ones whatever the device is set to: the same
        // values, to the letter, and the rule is a stronger one than that of every page.
        var dark = Assert.Single(rules, rule => rule.Selectors == ThemeColours.DarkRule && Gives(rule.Declarations, "--page"));

        Assert.Equal(dark.Declarations, device.Groups["declarations"].Value.Trim());

        // The dark rules also tell the browser that the page is dark, for what it paints
        // itself: its fields and its scroll bars. A light page is told by the page, in its head.
        Assert.EndsWith("color-scheme:dark", dark.Declarations);
        Assert.DoesNotContain("color-scheme", light.Declarations);

        // The light rule comes first, so that each of the others wins over it.
        Assert.True(styles.IndexOf(light.Declarations, StringComparison.Ordinal) < device.Index);
        Assert.True(device.Index < styles.IndexOf($"{ThemeColours.DarkRule}{{", StringComparison.Ordinal));
    }

    [Fact]
    public async Task The_device_is_asked_in_one_place_and_never_over_the_choice_of_a_user()
    {
        // The one rule of the test above, which a page that chose a theme is not held by. A
        // second rule that asked the device would hold for a user who chose the other theme:
        // their page would be light with the colours of a dark one, or the other way round.
        var asked = 0;

        foreach (var (_, styles) in await Stylesheets.AllAsync())
        {
            asked += Regex.Count(Stylesheets.WithoutComments(styles), DeviceIsDark);
        }

        Assert.Equal(1, asked);
    }

    [Fact]
    public async Task Every_colour_of_the_themes_has_a_light_value_and_a_dark_one_and_no_other_rule_gives_it_a_value()
    {
        var pages = await Stylesheets.OfThePagesAsync();
        var colours = ThemeColours.Of(pages);

        // The same names in both, in the same order: a colour that had one value alone would
        // be the colour of the other theme on half of the pages.
        Assert.NotEmpty(colours.Light);
        Assert.Equal(colours.Light.Keys, colours.Dark.Keys);

        // Only the rules of the themes give one of these names a value. A rule elsewhere that
        // did would change a colour for both themes, or for one part of a page, and no test of
        // the contrast would see it.
        var others = Stylesheets.SelectorsOf(pages)
            .Where(rule => !ThemeRules.RulesOfTheThemes.Contains(rule.Selector))
            .SelectMany(rule => ThemeColours.Named(rule.Declarations).Keys.Where(colours.Light.ContainsKey).Select(name => $"{rule.Selector} {{ {name} }}"));

        Assert.Empty(others);

        // The reference has two rules more, for an attribute that its own script writes: they
        // give the same values, and no page and no script of the application writes that attribute.
        var rules = Stylesheets.RulesOf(pages);

        Assert.Equal(colours.Light, ThemeColours.Named(Assert.Single(rules, rule => rule.Selectors == ":root[data-app-theme=\"light\"]").Declarations));
        Assert.Equal(colours.Dark, ThemeColours.Named(Assert.Single(rules, rule => rule.Selectors == ":root[data-app-theme=\"dark\"]").Declarations));

        Assert.DoesNotContain(await ServedScripts.AllAsync(), script => script.Read.Code.Contains("data-app-theme", StringComparison.Ordinal));
        Assert.DoesNotContain("data-app-theme", await StartPageAsync(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task Text_reads_on_what_it_is_written_on_in_both_themes()
    {
        var pages = await Stylesheets.OfThePagesAsync();
        var colours = ThemeColours.Of(pages);

        // Every colour that a rule writes text in, on every colour that a rule writes it on,
        // computed from the values that the stylesheet gives (WCAG 2.1, 1.4.3).
        Assert.Empty(TooFaint(colours, ThemeRules.Text, ThemeRules.ForText));

        // And what is drawn and tells something, which takes less (1.4.11).
        Assert.Empty(TooFaint(colours, ThemeRules.Drawn, ThemeRules.ForWhatIsDrawn));

        // Each pair is of colours that the stylesheet uses, and says where a page has it.
        Assert.All(ThemeRules.Text.Concat(ThemeRules.Drawn).Concat(ThemeRules.NotHeld), pair =>
        {
            Assert.Contains($"var({pair.Text})", pages, StringComparison.Ordinal);
            Assert.Contains($"var({pair.On})", pages, StringComparison.Ordinal);
            Assert.False(string.IsNullOrWhiteSpace(pair.Where), $"{pair.Text} on {pair.On} does not say where a page has it.");
        });

        // No pair is listed twice, and none is held that is written down as not held.
        var held = ThemeRules.Text.Select(pair => (pair.Text, pair.On)).ToList();

        Assert.Equal(held.Distinct(), held);
        Assert.Empty(held.Intersect(ThemeRules.NotHeld.Select(pair => (pair.Text, pair.On))));
    }

    [Fact]
    public async Task The_mark_of_a_model_reads_on_the_colour_of_every_provider()
    {
        var pages = Stylesheets.WithoutComments(await Stylesheets.OfThePagesAsync());
        var colours = ThemeColours.Of(pages);
        var rules = Stylesheets.SelectorsOf(pages);

        // The mark writes two letters in the colour of the text, on the surface of a panel
        // with a share of the colour of its provider mixed in.
        var mark = Assert.Single(rules, rule => rule.Selector == ThemeRules.MarkOfAModel);
        var mixed = Mixed().Match(mark.Declarations);

        Assert.True(mixed.Success, $"{ThemeRules.MarkOfAModel} does not mix its background from --pc and --surface any more, so this test cannot say how it reads.");
        Assert.Matches(@"(?<![-\w])color:var\(--ink\)", mark.Declarations);

        var share = double.Parse(mixed.Groups[1].Value, CultureInfo.InvariantCulture) / 100;

        // The colours that the mark is given: the one of each provider, and the one that it has by itself.
        var given = rules
            .Where(rule => rule.Selector.StartsWith(ThemeRules.MarkOfAModel, StringComparison.Ordinal))
            .Select(rule => GivenToTheMark().Match(rule.Declarations))
            .Where(colour => colour.Success)
            .Select(colour => colour.Groups[1].Value)
            .Distinct()
            .ToList();

        Assert.True(given.Count >= 5, $"The mark is given {given.Count} colours: one for each of the four providers, and one of its own.");

        foreach (var (theme, values) in colours.Both)
        {
            foreach (var name in given)
            {
                var surface = Colours.Over(ThemeColours.ColourOf(values, name), share, ThemeColours.ColourOf(values, "--surface"));
                var contrast = Colours.Contrast(ThemeColours.ColourOf(values, "--ink"), surface);

                Assert.True(
                    contrast >= ThemeRules.ForText,
                    string.Create(CultureInfo.InvariantCulture, $"The letters of the mark are --ink on {surface}, which is {share * 100:0.#} percent of {name}, on a {theme} page: {contrast:0.##} to 1."));
            }
        }
    }

    [Fact]
    public async Task What_shows_only_in_part_is_listed_and_its_text_reads_as_it_is_thinned()
    {
        var pages = await Stylesheets.OfThePagesAsync();
        var colours = ThemeColours.Of(pages);

        // The rules that show something only in part. Text that such a rule thins has less
        // contrast than its colours have, which the test of the colours does not see.
        var thinned = Stylesheets.SelectorsOf(pages)
            .Select(rule => (rule.Selector, Share: InPart().Match(rule.Declarations)))
            .Where(rule => rule.Share.Success)
            .Select(rule => (rule.Selector, Share: double.Parse("0" + rule.Share.Groups[1].Value, CultureInfo.InvariantCulture)))
            .Where(rule => rule.Share is > 0 and < 1)
            .ToList();

        var unlisted = thinned.Where(rule => !ThemeRules.InPart.ContainsKey(rule.Selector)).Select(rule => rule.Selector).ToList();

        Assert.True(
            unlisted.Count == 0,
            $"These rules show something only in part, and {nameof(ThemeRules)}.{nameof(ThemeRules.InPart)} does not list them: " +
            $"{string.Join(", ", unlisted)}. List each with the text that it thins, which is then held to the contrast of text, or with why " +
            "nothing holds it. See docs/themes.md.");

        Assert.Empty(ThemeRules.InPart.Keys.Except(thinned.Select(rule => rule.Selector)));

        Assert.All(ThemeRules.InPart, listed =>
        {
            Assert.False(string.IsNullOrWhiteSpace(listed.Value.What), $"{listed.Key} does not say what it is.");

            // Each names the text that it thins, or says why nothing holds it, and not both.
            Assert.True(
                listed.Value.Reads.Count > 0 != listed.Value.NotHeld is not null,
                $"{listed.Key} names the text that it thins, or says why nothing holds it.");
        });

        var wrong = new List<string>();

        foreach (var (selector, share) in thinned)
        {
            foreach (var (text, on) in ThemeRules.InPart[selector].Reads)
            {
                foreach (var (theme, values) in colours.Both)
                {
                    var surface = ThemeColours.ColourOf(values, on);
                    var contrast = Colours.Contrast(Colours.Over(ThemeColours.ColourOf(values, text), share, surface), surface);

                    if (contrast < ThemeRules.ForText)
                    {
                        wrong.Add(string.Create(
                            CultureInfo.InvariantCulture,
                            $"{selector} shows {text} on {on} at {share * 100:0.#} percent, which reads with {contrast:0.##} to 1 on a {theme} page."));
                    }
                }
            }
        }

        Assert.True(wrong.Count == 0, string.Join(Environment.NewLine, wrong));
    }

    [Fact]
    public async Task What_the_application_added_to_the_reference_writes_no_colour_of_its_own()
    {
        var reference = Reference();
        var served = Lines(await Stylesheets.OfThePagesAsync());
        var start = served.IndexOf(reference[0].Replace(ThemeRules.OfTheReference, ThemeRules.OfThePages, StringComparison.Ordinal));

        Assert.True(start >= 0, "The stylesheet of the pages does not hold the reference.");

        // What stands before the reference and after it, without what it says about itself,
        // and without the fonts, which declare no colour.
        var added = FontFace().Replace(
            Stylesheets.WithoutComments(string.Join('\n', served.Take(start).Concat(served.Skip(start + reference.Count)))),
            string.Empty);

        var rules = Stylesheets.RulesOf(added);

        Assert.NotEmpty(rules);

        // Every colour that it declares is one of the themes, by its name: a colour that is
        // written out is the colour of one theme, on the pages of both.
        Assert.Empty(rules.SelectMany(rule => WrittenOut().Matches(rule.Declarations).Select(colour => $"{rule.Selectors} {{ {colour.Value} }}")));

        // And it gives no colour of the themes another value.
        var colours = ThemeColours.Of(string.Join('\n', served));

        Assert.All(ThemeColours.NamesGivenIn(added), name => Assert.False(
            colours.Light.ContainsKey(name),
            $"What the application added to the reference gives {name} a value. A colour of the themes has its values in the rules of the themes alone."));
    }

    [Fact]
    public async Task The_dialog_that_rejoins_the_server_brings_no_colour_of_its_own()
    {
        // The dialog looks as every dialog of the pages does, in the colours of the theme of
        // its page (FR-THM-1): its button is the button of the pages, whose contrast is held
        // with the colours of the themes above. Its own stylesheet, beside its component, is
        // out of the reach of the themes, so it names no colour and no scheme: only what the
        // framework asks of the dialog, which part of it shows in which state.
        var styles = Stylesheets.WithoutComments(
            (await Stylesheets.AllAsync()).Single(sheet => sheet.Styles.Contains("#components-reconnect-modal", StringComparison.Ordinal)).Styles);

        Assert.DoesNotContain("color-scheme", styles);
        Assert.DoesNotMatch(@":[^;{}]*#[0-9a-fA-F]{3,8}\b", styles);
        Assert.DoesNotMatch(@"rgba?\(|hsla?\(|oklch\(", styles);

        // Where it says a colour at all, it says a colour of the themes, by its name.
        Assert.DoesNotMatch(@"(?<![-a-z])(color|background|background-color|border-color|fill|stroke)\s*:(?>\s*)(?!var\(--)", styles);
    }

    [Fact]
    public async Task No_stylesheet_writes_a_word()
    {
        // What a stylesheet writes into a page is nothing, or a sign: a text of the
        // application is in a text class, and a stylesheet holds none (NFR-USA-4).
        foreach (var (name, styles) in await Stylesheets.AllAsync())
        {
            var written = Content().Matches(Stylesheets.WithoutComments(styles))
                .Select(content => content.Groups[1].Value.Trim())
                .Where(said => Unescaped(said).EnumerateRunes().Any(Rune.IsLetter) && said is not ("none" or "normal"))
                .Select(said => $"{name}: content: {said}");

            Assert.Empty(written);
        }
    }

    [Theory]
    [InlineData("#000000", "#ffffff", 21)]
    [InlineData("#ffffff", "#ffffff", 1)]
    [InlineData("#767676", "#ffffff", 4.54)]
    [InlineData("#b3261e", "#ffffff", 6.54)]
    [InlineData("#606B82", "#EDF0F4", 4.68)]
    public void The_contrast_of_two_colours_is_the_one_of_WCAG(string colour, string page, double contrast)
    {
        Assert.Equal(contrast, Colours.Contrast(colour, page), 0.01);
        Assert.Equal(contrast, Colours.Contrast(page, colour), 0.01);
    }

    [Theory]
    [InlineData("#000000", 0.4, "#ffffff", "#999999")]
    [InlineData("#000000", 0.5, "#ffffff", "#808080")]
    [InlineData("#ffffff", 0.5, "#1e1e1e", "#8f8f8f")]
    [InlineData("#b3261e", 1, "#ffffff", "#b3261e")]
    [InlineData("#b3261e", 0, "#1e1e1e", "#1e1e1e")]
    [InlineData("#EB6834", 0.22, "#FBFCFD", "#f7dbd1")]
    public void A_colour_of_which_a_share_is_there_is_that_much_of_itself_on_what_is_under_it(string colour, double share, string under, string seen)
    {
        Assert.Equal(seen, Colours.Over(colour, share, under));
    }

    /// <summary>The pairs of a list that read with less than they are to, each with what was measured, in the theme that it was measured in.</summary>
    private static List<string> TooFaint(ThemeColours colours, IReadOnlyList<TextOn> pairs, double atLeast) =>
    [
        .. from pair in pairs
           from theme in colours.Both
           let text = ThemeColours.ColourOf(theme.Values, pair.Text)
           let under = ThemeColours.ColourOf(theme.Values, pair.On)
           let contrast = Colours.Contrast(text, under)
           where contrast < atLeast
           select string.Create(
               CultureInfo.InvariantCulture,
               $"{pair.Text} ({text}) on {pair.On} ({under}) reads with {contrast:0.##} to 1 on a {theme.Theme} page, and is to read with {atLeast:0.#}. {pair.Where}"),
    ];

    /// <summary>The stylesheet of the reference design, line by line, as the tests keep it: see Themes/Reference.</summary>
    private static IReadOnlyList<string> Reference() =>
        Lines(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "Themes", "Reference", "terminal.css")).TrimEnd('\n', '\r'));

    /// <summary>A stylesheet line by line, whatever its lines end with.</summary>
    private static List<string> Lines(string styles) => [.. styles.Split('\n').Select(line => line.TrimEnd('\r'))];

    /// <summary>The start page, as a visitor is sent it.</summary>
    private static async Task<string> StartPageAsync()
    {
        using var application = new LoggedApplication(LoggedApplication.Settings());
        using var client = application.CreateClient();

        return await client.PageAsync("/");
    }

    /// <summary>Whether a rule gives a name a value.</summary>
    private static bool Gives(string declarations, string name) => ThemeColours.Named(declarations).ContainsKey(name);

    /// <summary>Whether a line of the reference is one of the rules that give a light page its colours.</summary>
    private static bool IsOfALightPage(string line) => ThemeRules.LightRules.Any(begins => line.StartsWith(begins, StringComparison.Ordinal));

    /// <summary>A line as a failure shows it: its beginning, when it is long.</summary>
    private static string Shown(string line) => line.Length > 200 ? line[..200] + "…" : line;

    /// <summary>What a stylesheet writes with <c>content</c>, with each sign that it names by its number as the sign itself.</summary>
    private static string Unescaped(string said) =>
        Escape().Replace(said, sign => char.ConvertFromUtf32(int.Parse(sign.Groups[1].Value, NumberStyles.HexNumber, CultureInfo.InvariantCulture)));

    // The rule that gives the dark colours to a page on a device that is set to dark.
    [GeneratedRegex(@"@media\s*\(prefers-color-scheme:\s*dark\)\s*\{(?<selector>[^{}]+)\{(?<declarations>[^{}]*)\}\s*\}")]
    private static partial Regex ForADarkDevice();

    // A colour by its number, or as a function of its parts, or by a name of its own. A colour
    // that is mixed from colours of the themes is none of these.
    [GeneratedRegex(
        @"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(" +
        @"|(?<=[:\s,(])(?:black|white|red|green|blue|yellow|orange|purple|gray|grey|silver|navy|teal|maroon)(?=[;\s,)}!]|$)")]
    private static partial Regex WrittenOut();

    // A background that is mixed from the colour that the mark is given and the surface of a panel.
    [GeneratedRegex(@"color-mix\(in srgb,\s*var\(--pc\)\s+(\d+(?:\.\d+)?)%,\s*var\(--surface\)\)")]
    private static partial Regex Mixed();

    [GeneratedRegex(@"(?<![\w-])--pc:\s*var\((--[a-z0-9-]+)\)")]
    private static partial Regex GivenToTheMark();

    // How far a rule shows what it is for.
    [GeneratedRegex(@"(?<![-\w])opacity:\s*(\d*\.?\d+)")]
    private static partial Regex InPart();

    [GeneratedRegex(@"@font-face\s*\{[^{}]*\}")]
    private static partial Regex FontFace();

    [GeneratedRegex(@"(?<![-\w])content\s*:\s*([^;}]*)")]
    private static partial Regex Content();

    // A sign that a stylesheet names by its number.
    [GeneratedRegex(@"\\([0-9a-fA-F]{1,6})\s?")]
    private static partial Regex Escape();
}
