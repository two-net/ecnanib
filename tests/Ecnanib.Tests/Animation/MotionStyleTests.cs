using System.Globalization;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Scripts;
using Ecnanib.Tests.Themes;

namespace Ecnanib.Tests.Animation;

/// <summary>
/// What moves on the pages is in the stylesheet of the pages alone, and is what the reference
/// design has: the desk of an agent's team (FR-ANI-1), a figure that changes and a chart that
/// draws itself (FR-ANI-2), a page, a dialog, a notice, and an item of a list (FR-ANI-3). These
/// tests hold the stylesheet to what all of it rests on, by <see cref="MotionRules"/>: that
/// everything ends at once for a device that asks for reduced motion and for an account that
/// reduced it, and that nothing takes that back (FR-ANI-4); that a change of the interface is
/// short, and what takes longer is listed as what it is (FR-ANI-5); that what moves for as long
/// as its state lasts is of a state that is live, and rests while nobody sees it (FR-ANI-5,
/// FR-ANI-6); that a change moves nothing around it (FR-ANI-6); and that the times which the
/// scripts read are said here. See docs/motion.md.
/// </summary>
/// <remarks>
/// None of these tests drives a browser: that what moves looks right is seen by hand, as
/// docs/motion.md says. What is held here are the rules of the stylesheets, as the application
/// serves them.
/// </remarks>
public partial class MotionStyleTests
{
    /// <summary>Something that a rule has move: an animation, or one part of a change.</summary>
    /// <param name="Rule">The selector of the rule.</param>
    /// <param name="Of">The name of the steps of an animation, or what a change changes.</param>
    /// <param name="Times">The times that it says: how long it takes, and anything after that is a wait.</param>
    /// <param name="Lasts">Whether it goes on for as long as its rule holds.</param>
    /// <param name="Said">The whole of it, as the stylesheet writes it.</param>
    private sealed record Moving(string Rule, string Of, IReadOnlyList<TimeSpan> Times, bool Lasts, string Said)
    {
        public TimeSpan Takes => Times.Count > 0 ? Times[0] : TimeSpan.Zero;

        public override string ToString() => $"{Rule} {{ {Said} }}";
    }

    [Fact]
    public async Task Everything_ends_at_once_for_a_device_that_asks_for_reduced_motion_and_for_an_account_that_reduced_it()
    {
        var styles = await PagesAsync();

        // The two rules that end what moves: each ends every animation and every change, of
        // every element and of what is drawn before and after one.
        var switches = Stylesheets.RulesOf(styles).Where(rule => Declares(rule.Declarations, "animation-duration")).ToList();

        Assert.Equal(2, switches.Count);
        Assert.All(switches, rule =>
        {
            Assert.Matches(@"(?<![-\w])animation-duration:\s*\.?0*1ms\s*!important", rule.Declarations);
            Assert.Matches(@"(?<![-\w])animation-iteration-count:\s*1\s*!important", rule.Declarations);
            Assert.Matches(@"(?<![-\w])transition-duration:\s*\.?0*1ms\s*!important", rule.Declarations);
        });

        // For a device that asks for reduced motion, unless its user chose that the pages move
        // all the same: a page says "full" then, and the rule is not for it.
        var device = Assert.Single(ForReducedMotion(styles), rule => Declares(rule.Declarations, "animation-duration"));

        Assert.Equal(Everything(MotionRules.UnlessFull), Each(device.Selectors));

        // And for an account that reduced what moves, whatever its device asks: the rule
        // stands under no condition.
        var account = Assert.Single(switches, rule => rule != device);

        Assert.Equal(Everything(MotionRules.Reduced), Each(account.Selectors));
        Assert.Equal(0, Depth(styles, styles.IndexOf($"{MotionRules.Reduced} *", StringComparison.Ordinal)));

        // No rule asks a device that wants no less: what moves is given to every page, and
        // taken from those two.
        Assert.DoesNotContain("no-preference", styles, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Nothing_takes_back_what_those_two_rules_end()
    {
        var styles = await PagesAsync();

        // They end what moves by saying so over every other rule. A rule that said the same of
        // its own animation would win over them.
        var over = Stylesheets.SelectorsOf(styles)
            .Where(rule => !rule.Selector.StartsWith(MotionRules.UnlessFull, StringComparison.Ordinal)
                && !rule.Selector.StartsWith(MotionRules.Reduced, StringComparison.Ordinal))
            .SelectMany(rule => Said().Matches(rule.Declarations)
                .Where(said => said.Value.Contains("!important", StringComparison.Ordinal))
                .Select(said => $"{rule.Selector} {{ {said.Value.Trim()} }}"));

        Assert.Empty(over);

        // And they end how long something takes, and not how long it waits: so nothing waits.
        // An animation and each part of a change say one time, in the one place that gives
        // them, and no rule says a time of theirs apart. Whether an animation plays is no time.
        var moving = Animated(styles).Concat(Changes(styles)).ToList();

        Assert.NotEmpty(moving);
        Assert.All(moving, moves => Assert.True(moves.Times.Count == 1, $"{moves} says {moves.Times.Count} times: how long it takes, and no wait."));

        var apart = Stylesheets.SelectorsOf(styles)
            .Where(rule => !Declares(rule.Declarations, "animation-duration"))
            .SelectMany(rule => Apart().Matches(rule.Declarations).Select(said => $"{rule.Selector} {{ {said.Value.Trim()} }}"));

        Assert.Empty(apart);
    }

    [Fact]
    public async Task What_moves_is_in_the_stylesheet_of_the_pages_alone()
    {
        // The other stylesheet is the one of the styles beside a component, which holds the
        // look of the dialog that rejoins the server: nothing of it moves. So one stylesheet
        // is held to the rules of what moves.
        var pages = await Stylesheets.OfThePagesAsync();

        foreach (var (name, styles) in (await Stylesheets.AllAsync()).Where(sheet => sheet.Styles != pages))
        {
            var others = Stylesheets.WithoutComments(styles);

            Assert.Empty(MovingAtAll().Matches(others).Select(moving => $"{name}: {Stylesheets.RuleOf(others, moving.Index)} {{ {moving.Value.Trim()} }}"));
            Assert.DoesNotContain("prefers-reduced-motion", others, StringComparison.Ordinal);
        }
    }

    [Fact]
    public async Task A_change_of_the_interface_takes_between_150_and_400_milliseconds()
    {
        var styles = await PagesAsync();

        // Whatever ends and is not listed as something that takes longer is a change of the
        // interface: an animation that ends, and each part of a change.
        var changes = Animated(styles).Where(animation => !animation.Lasts)
            .Concat(Changes(styles))
            .Where(moves => !MotionRules.Longer.ContainsKey(moves.Rule))
            .ToList();

        Assert.NotEmpty(changes);

        var wrong = changes
            .Where(moves => moves.Takes < MotionRules.Shortest || moves.Takes > MotionRules.Longest)
            .Select(moves => $"{moves} takes {moves.Takes.TotalMilliseconds} ms.")
            .ToList();

        Assert.True(
            wrong.Count == 0,
            $"A change of the interface takes 150 to 400 milliseconds (FR-ANI-5): {Environment.NewLine}{string.Join(Environment.NewLine, wrong)}" +
            $"{Environment.NewLine}Where it is something of the desk, of a figure, or of a chart that the reference gives its own time, list " +
            $"its rule in {nameof(MotionRules)}.{nameof(MotionRules.Longer)}, with what it is.");

        // The interface proper is among them: going to a page, a dialog and what dims the page
        // under it, and a notice that comes and goes, each by the name of its steps.
        Assert.All(MotionRules.OfTheInterface.Keys, name =>
        {
            var given = Animated(styles).Where(animation => animation.Of == name).ToList();

            Assert.True(given.Count > 0, $"No rule gives the animation {name} any more.");
            Assert.All(given, animation =>
            {
                Assert.False(animation.Lasts, animation.ToString());
                Assert.InRange(animation.Takes, MotionRules.Shortest, MotionRules.Longest);
            });
        });

        // And so are the controls: a choice, a switch, and a button, with their parts.
        Assert.All(MotionRules.Controls, control => Assert.False(
            MotionRules.Longer.ContainsKey(control),
            $"{control} is a control, and is listed as taking longer than a change of the interface."));
        Assert.Contains(changes, moves => moves.Rule == ".seg button");
        Assert.Contains(changes, moves => moves.Rule == ".sw");
    }

    [Fact]
    public async Task What_takes_longer_is_listed_as_what_it_is_and_ends()
    {
        var styles = await PagesAsync();
        var moving = Animated(styles).Concat(Changes(styles)).ToList();

        Assert.All(MotionRules.Longer, listed =>
        {
            var ofTheRule = moving.Where(moves => moves.Rule == listed.Key).ToList();

            Assert.True(
                ofTheRule.Count > 0,
                $"{nameof(MotionRules)}.{nameof(MotionRules.Longer)} lists {listed.Key}, and no rule of that selector moves anything any more. Remove the entry.");
            Assert.False(string.IsNullOrWhiteSpace(listed.Value), $"{listed.Key} does not say what it is.");

            // It ends: what goes on is listed as that, and held to other rules.
            Assert.All(ofTheRule, moves => Assert.False(moves.Lasts, moves.ToString()));

            var longest = ofTheRule.Max(moves => moves.Takes);

            Assert.True(
                longest > MotionRules.Longest,
                $"{listed.Key} takes {longest.TotalMilliseconds} ms, which is no longer than a change of the interface. Remove the entry.");
            Assert.True(
                longest <= MotionRules.LongestOfAll,
                $"{listed.Key} takes {longest.TotalMilliseconds} ms. What ends is over within {MotionRules.LongestOfAll.TotalSeconds} seconds.");
        });
    }

    [Fact]
    public async Task What_moves_for_as_long_as_its_state_lasts_is_of_a_state_that_is_live_and_rests_while_nobody_sees_it()
    {
        var styles = await PagesAsync();

        var lasting = Animated(styles).Where(animation => animation.Lasts).ToList();

        // Continuous animation is used only for a state that is live (FR-ANI-5): each is
        // listed with the state that it is of, and nothing else goes on by itself.
        Assert.Equal(
            MotionRules.Lasting.Keys.Order(StringComparer.Ordinal),
            lasting.Select(animation => animation.Rule).Order(StringComparer.Ordinal));
        Assert.All(MotionRules.Lasting, listed => Assert.False(string.IsNullOrWhiteSpace(listed.Value), $"{listed.Key} does not say which state it is of."));

        // Nothing flashes more than three times per second: one round of each takes a third of
        // a second, or longer.
        Assert.All(lasting, animation => Assert.True(
            animation.Takes >= MotionRules.ShortestRound,
            $"{animation} goes round in {animation.Takes.TotalMilliseconds} ms."));

        // And each rests in a tab that nobody sees, and in a part of the page that is off the
        // screen (FR-ANI-6): the script of what moves marks both, and a rule pauses each there.
        var paused = Stylesheets.SelectorsOf(styles)
            .Where(rule => Regex.IsMatch(rule.Declarations, @"(?<![-\w])animation-play-state:\s*paused"))
            .Select(rule => rule.Selector)
            .ToHashSet(StringComparer.Ordinal);

        Assert.All(MotionRules.Lasting.Keys, rule =>
        {
            Assert.True(
                paused.Contains($"{MotionRules.Hidden} {rule}"),
                $"{rule} goes on in a tab that nobody sees. Pause it under {MotionRules.Hidden}.");

            Assert.True(
                MotionRules.NeverOffTheScreen.ContainsKey(rule) || paused.Contains($"{MotionRules.OffTheScreen} {rule}"),
                $"{rule} goes on in a part of the page that is off the screen. Pause it under {MotionRules.OffTheScreen}.");
        });

        // No rule pauses what does not go on, and nothing is excused that is not listed as going on.
        var resting = MotionRules.Lasting.Keys
            .SelectMany(rule => new[] { $"{MotionRules.Hidden} {rule}", $"{MotionRules.OffTheScreen} {rule}", $"{MotionRules.PausedPart} {rule}" })
            .ToHashSet(StringComparer.Ordinal);

        // What can stand in a part of a page that its user paused rests there as well: such a
        // part is written once, and no state of it lasts.
        Assert.All(MotionRules.Lasting.Keys.Except(MotionRules.NeverOffTheScreen.Keys), rule => Assert.True(
            paused.Contains($"{MotionRules.PausedPart} {rule}"),
            $"{rule} goes on in a part of a page that its user paused. Pause it under {MotionRules.PausedPart}."));

        Assert.All(paused, rule => Assert.True(resting.Contains(rule), $"A rule pauses {rule}, which is not listed as going on by itself."));
        Assert.Empty(MotionRules.NeverOffTheScreen.Keys.Except(MotionRules.Lasting.Keys));
        Assert.All(MotionRules.NeverOffTheScreen, listed => Assert.False(string.IsNullOrWhiteSpace(listed.Value)));

        // The two marks are a script's to set: without one that does, the rules would pause nothing.
        var scripts = await ServedScripts.AllAsync();

        Assert.Contains(scripts, script => script.Read.Literals.Contains("data-hidden"));
        Assert.Contains(scripts, script => script.Read.Literals.Contains("data-offscreen"));
    }

    [Fact]
    public async Task A_change_changes_what_is_painted_and_moves_nothing_around_it()
    {
        var pages = await Stylesheets.OfThePagesAsync();
        var styles = Stylesheets.WithoutSteps(pages);

        // A change names what it changes, and never everything. What it names is painted, and
        // the browser lays nothing out again for it: but for a bar that grows inside a track of
        // a size of its own, by the rules that are listed for it.
        var changes = Changes(styles);

        Assert.NotEmpty(changes);
        Assert.All(changes, change => Assert.True(
            MotionRules.Changed.ContainsKey(change.Of)
                || (MotionRules.Bars.ContainsKey(change.Rule) && MotionRules.OfABar.Contains(change.Of)),
            $"{change} changes {change.Of}, which may move what is around it (FR-ANI-6). Change what is painted: " +
            $"{string.Join(", ", MotionRules.Changed.Keys)}."));

        Assert.All(MotionRules.Bars.Keys, bar => Assert.Contains(changes, change => change.Rule == bar && MotionRules.OfABar.Contains(change.Of)));

        // And so do the steps of every animation.
        var steps = Stylesheets.StepsOf(pages);

        Assert.NotEmpty(steps);
        Assert.All(steps, moving => Assert.All(
            Declared().Matches(moving.Steps).Select(declared => declared.Groups[1].Value),
            property => Assert.True(
                MotionRules.Changed.ContainsKey(property),
                $"The steps of {moving.Name} change {property}, which may move what is around it (FR-ANI-6).")));
    }

    [Fact]
    public async Task An_animation_has_its_steps_beside_it_and_no_steps_are_left_over()
    {
        var pages = await Stylesheets.OfThePagesAsync();

        var named = Animated(Stylesheets.WithoutSteps(pages)).Select(animation => animation.Of).Distinct().Order(StringComparer.Ordinal).ToList();
        var steps = Stylesheets.StepsOf(pages).Select(moving => moving.Name).Order(StringComparer.Ordinal).ToList();

        // An animation whose steps are not there moves nothing, and says nothing of it.
        Assert.NotEmpty(steps);
        Assert.Equal(steps, named);
        Assert.Equal(steps.Distinct(), steps);
    }

    [Fact]
    public async Task A_figure_counts_for_the_time_of_a_change_and_for_none_where_what_moves_is_reduced()
    {
        var styles = await PagesAsync();

        // How long a figure counts is read by a script, which the two rules that end what
        // moves do not reach: so the time itself is none for a device that asks for reduced
        // motion, and for an account that reduced it (FR-ANI-2, FR-ANI-4).
        var said = Property(MotionRules.FigureChange).Matches(styles)
            .Select(time => (Rule: Stylesheets.Spaced(Stylesheets.RuleOf(styles, time.Index)), Time: TimeOf(Time().Match(time.Groups[1].Value)), At: time.Index))
            .ToList();

        Assert.Equal(3, said.Count);

        var counts = Assert.Single(said, time => time.Rule == ":root");

        Assert.InRange(counts.Time, MotionRules.Shortest, MotionRules.Longest);
        Assert.Equal(0, Depth(styles, counts.At) - 1);

        var account = Assert.Single(said, time => time.Rule == MotionRules.Reduced);

        Assert.Equal(TimeSpan.Zero, account.Time);
        Assert.Equal(0, Depth(styles, account.At) - 1);

        var device = Assert.Single(said, time => time.Rule == MotionRules.UnlessFull);

        Assert.Equal(TimeSpan.Zero, device.Time);
        Assert.Contains(ForReducedMotion(styles), rule => rule.Selectors == MotionRules.UnlessFull && Declares(rule.Declarations, MotionRules.FigureChange));

        // The rule of every page comes first, so that the other two win over it.
        Assert.True(counts.At < account.At && counts.At < device.At);
    }

    [Fact]
    public async Task The_times_that_the_scripts_read_are_said_by_the_stylesheet_once_and_for_every_device()
    {
        var styles = await PagesAsync();

        Assert.All(MotionRules.Times, listed =>
        {
            // Said once, for the first element of every page, and under no condition: a time
            // is nothing that moves.
            var said = Assert.Single(Property(listed.Key).Matches(styles));

            Assert.Equal(":root", Stylesheets.Spaced(Stylesheets.RuleOf(styles, said.Index)));
            Assert.Equal(0, Depth(styles, said.Index) - 1);
            Assert.InRange(TimeOf(Time().Match(said.Groups[1].Value)), listed.Value.AtLeast, listed.Value.AtMost);
            Assert.False(string.IsNullOrWhiteSpace(listed.Value.What), $"{listed.Key} does not say what it is.");
        });

        // These, and how long a figure counts, are the times that the scripts read: each that a
        // script reads is given, and none is given that no script reads.
        var read = (await ServedScripts.AllAsync())
            .SelectMany(script => Read().Matches(script.Read.Code).Select(name => name.Groups[1].Value))
            .Distinct()
            .Order(StringComparer.Ordinal);

        Assert.Equal(MotionRules.Times.Keys.Append(MotionRules.FigureChange).Order(StringComparer.Ordinal), read);
    }

    /// <summary>The stylesheet of the pages without what it says about itself and without the steps of its animations, as the application serves it.</summary>
    private static async Task<string> PagesAsync() => Stylesheets.WithoutSteps(await Stylesheets.OfThePagesAsync());

    /// <summary>
    /// The animations that a stylesheet gives, each with the selector that it is given to. A
    /// rule that gives none, to have something stand still, is not one.
    /// </summary>
    private static List<Moving> Animated(string styles) =>
    [
        .. Stylesheets.SelectorsOf(styles).SelectMany(rule => Animation().Matches(rule.Declarations)
            .Select(animation => animation.Groups[1].Value.Trim())
            .Where(said => said != "none")
            .Select(said =>
            {
                // It is given by itself: of two in one place, the times of the second would be
                // read as the wait of the first.
                Assert.False(Bracketed().Replace(said, string.Empty).Contains(','), $"An animation is given by itself: {rule.Selector} {{ {said} }}");

                return new Moving(
                    rule.Selector,
                    said.Split(' ')[0],
                    [.. Time().Matches(said).Select(TimeOf)],
                    said.Split(' ').Contains("infinite"),
                    $"animation:{said}");
            })),
    ];

    /// <summary>
    /// The changes that a stylesheet gives, each part by itself: what it changes, with the
    /// selector that it is given to. A rule that gives none is not one.
    /// </summary>
    private static List<Moving> Changes(string styles) =>
    [
        .. Stylesheets.SelectorsOf(styles).SelectMany(rule => Transition().Matches(rule.Declarations)
            .Select(change => change.Groups[1].Value.Trim())
            .Where(said => said != "none")
            .SelectMany(said => Parts(said).Select(part => new Moving(
                rule.Selector,
                part.Split(' ')[0],
                [.. Time().Matches(part).Select(TimeOf)],
                Lasts: false,
                $"transition:{part}")))),
    ];

    /// <summary>The parts of a change: one for each thing that it changes, at the commas that are in no brackets.</summary>
    private static IEnumerable<string> Parts(string said)
    {
        var depth = 0;
        var from = 0;

        for (var at = 0; at < said.Length; at++)
        {
            depth += said[at] == '(' ? 1 : said[at] == ')' ? -1 : 0;

            if (said[at] == ',' && depth == 0)
            {
                yield return said[from..at].Trim();
                from = at + 1;
            }
        }

        yield return said[from..].Trim();
    }

    /// <summary>The rules that a stylesheet has for a device that asks for reduced motion.</summary>
    private static List<(string Selectors, string Declarations)> ForReducedMotion(string styles)
    {
        var rules = new List<(string, string)>();

        foreach (Match asked in ReducedMotion().Matches(styles))
        {
            // To the brace that closes the one which the question opens.
            var opened = asked.Index + asked.Length - 1;
            var closed = opened;

            for (var depth = 1; depth > 0;)
            {
                closed = styles.IndexOfAny(['{', '}'], closed + 1);
                depth += styles[closed] == '{' ? 1 : -1;
            }

            rules.AddRange(Stylesheets.RulesOf(styles[(opened + 1)..closed]));
        }

        return rules;
    }

    /// <summary>How many braces are open at a place of a stylesheet: one inside a rule, and one more for each condition around it.</summary>
    private static int Depth(string styles, int index)
    {
        Assert.True(index >= 0, "The stylesheet does not have what was looked for.");

        return styles.AsSpan(0, index).Count('{') - styles.AsSpan(0, index).Count('}');
    }

    /// <summary>The three selectors of everything on a page: every element, and what is drawn before and after one.</summary>
    private static string[] Everything(string page) => [$"{page} *", $"{page} *::before", $"{page} *::after"];

    /// <summary>The selectors of a rule, each by itself.</summary>
    private static IEnumerable<string> Each(string selectors) => selectors.Split(',').Select(selector => selector.Trim());

    /// <summary>Whether a rule declares something of a name.</summary>
    private static bool Declares(string declarations, string name) => Regex.IsMatch(declarations, $@"(?<![-\w]){Regex.Escape(name)}\s*:");

    /// <summary>A time as a stylesheet writes it: <c>300ms</c>, <c>1.5s</c>.</summary>
    private static TimeSpan TimeOf(Match time)
    {
        Assert.True(time.Success, "A time was expected.");

        var number = double.Parse(time.Groups[1].Value, CultureInfo.InvariantCulture);

        return time.Groups[2].Value == "ms" ? TimeSpan.FromMilliseconds(number) : TimeSpan.FromSeconds(number);
    }

    /// <summary>What a stylesheet gives a custom property of a name.</summary>
    private static Regex Property(string name) => new($@"(?<![-\w]){Regex.Escape(name)}\s*:([^;}}]*)");

    // Whatever has something move: a change, an animation, and the steps of one.
    [GeneratedRegex(@"(?<![-\w])(?:transition|animation)(?:-[a-z-]+)?\s*:[^;}]*|@keyframes\s+[\w-]+")]
    private static partial Regex MovingAtAll();

    // What a rule says of a change or of an animation, whole or in part.
    [GeneratedRegex(@"(?<![-\w])(?:transition|animation)(?:-[a-z-]+)?\s*:[^;}]*")]
    private static partial Regex Said();

    [GeneratedRegex(@"(?<![-\w])transition\s*:([^;}]*)")]
    private static partial Regex Transition();

    [GeneratedRegex(@"(?<![-\w])animation\s*:([^;}]*)")]
    private static partial Regex Animation();

    // What is said of an animation or of a change apart from where it is given, but whether an animation plays.
    [GeneratedRegex(@"(?<![-\w])(?:animation|transition)-(?!play-state\b)[a-z-]+\s*:[^;}]*")]
    private static partial Regex Apart();

    // What is in brackets, such as the points of a curve that an animation eases by.
    [GeneratedRegex(@"\([^()]*\)")]
    private static partial Regex Bracketed();

    [GeneratedRegex(@"(?<![\w.-])(\d*\.?\d+)(ms|s)\b")]
    private static partial Regex Time();

    [GeneratedRegex(@"@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{")]
    private static partial Regex ReducedMotion();

    [GeneratedRegex(@"(?<=[{;]\s*)([a-z-]+)\s*:")]
    private static partial Regex Declared();

    // A time of the stylesheet that a script reads, by its name.
    [GeneratedRegex("timeOf\\(\"(--[a-z-]+)\"\\)")]
    private static partial Regex Read();
}
