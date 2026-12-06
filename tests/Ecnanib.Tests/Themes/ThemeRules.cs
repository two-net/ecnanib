namespace Ecnanib.Tests.Themes;

/// <summary>Text of one colour of the themes on a surface of another, with where a page has it.</summary>
/// <param name="Text">The name of the colour of the text.</param>
/// <param name="On">The name of the colour that it is written on.</param>
/// <param name="Where">Where a page has the one on the other.</param>
internal sealed record TextOn(string Text, string On, string Where);

/// <summary>A rule that shows what it is for only in part, as <c>opacity</c> says it.</summary>
/// <param name="What">What the rule is for.</param>
/// <param name="Reads">The text that it thins, each with what it is written on: held to the contrast of text, thinned as the rule says.</param>
/// <param name="NotHeld">Why its text is held to no contrast, where it is not.</param>
internal sealed record ShownInPart(string What, IReadOnlyList<(string Text, string On)> Reads, string? NotHeld = null);

/// <summary>
/// The colours of the pages, in one place (FR-THM-5): which colour of the themes is text on
/// which, and what may show only in part. The stylesheet of the pages is the one of the
/// reference design, and its colours are the reference's: this file says what they are held
/// to, <c>docs/themes.md</c> explains it, and <see cref="ThemeStyleTests"/> computes it from
/// the values that the stylesheet gives, for a light page and for a dark one.
/// </summary>
/// <remarks>
/// <para>
/// <b>A pair is listed when a rule of the stylesheet writes the one on the other.</b> The list
/// is kept by hand, as the stylesheet is read: a rule that writes text in a colour on a surface
/// that is not listed here is held by nothing until it is. The run that drives a browser,
/// <c>AccessibilityBrowserTests</c>, measures what a screen shows, and finds such a pair where a
/// screen has it.
/// </para>
/// <para>
/// <b>What the reference has and does not reach is written down, and not asserted.</b> The
/// stylesheet is not changed for it: see "Not built yet" in docs/themes.md, and
/// <see cref="NotHeld"/>.
/// </para>
/// </remarks>
internal static class ThemeRules
{
    /// <summary>What WCAG 2.1 AA asks of text of the size of the text of a page (1.4.3).</summary>
    public const double ForText = 4.5;

    /// <summary>What WCAG 2.1 AA asks of what is drawn and tells something, and of what shows where the keyboard is (1.4.11).</summary>
    public const double ForWhatIsDrawn = 3;

    /// <summary>The one colour of the reference that the pages have another value for: the text that is set back.</summary>
    public const string Changed = "--muted";

    /// <summary>What the reference gives it on a light page: 3.94 to 1 on the page, and 4.38 on a panel.</summary>
    public const string OfTheReference = "#6B7790";

    /// <summary>What the pages give it on a light page: darkened just enough to read on the page, on a panel, and on a station of the desk.</summary>
    public const string OfThePages = "#606B82";

    /// <summary>
    /// The rules of the reference that give a light page its colours, each as its line begins:
    /// the one that the application uses, and the one of an attribute that the script of the
    /// reference writes and nothing of the application does.
    /// </summary>
    public static readonly IReadOnlyList<string> LightRules = [":root{--page:", ":root[data-app-theme=\"light\"]{--page:"];

    /// <summary>
    /// The rules that give the colours of the themes their values, by their selectors: a light
    /// page, a dark page of a device that is set to dark, a dark page that says so, and the
    /// two of the reference that no page uses. No other rule gives one of these colours a value.
    /// </summary>
    public static readonly IReadOnlyList<string> RulesOfTheThemes =
    [
        ":root",
        ":root:not([data-theme=\"light\"])",
        ":root[data-theme=\"dark\"]",
        ":root[data-app-theme=\"light\"]",
        ":root[data-app-theme=\"dark\"]",
    ];

    /// <summary>
    /// The text of the pages: every colour that a rule writes text in, on every colour that a
    /// rule writes it on. Each reads with a contrast of <see cref="ForText"/> to 1 or more, on
    /// a light page and on a dark one.
    /// </summary>
    public static readonly IReadOnlyList<TextOn> Text =
    [
        new("--ink", "--page", "The text of a page, its headings, and the bar."),
        new("--ink", "--surface", "The text of a panel, a table, a field, a button, a dialog, and a notice."),
        new("--ink", "--surface-2", "The text of a station of the desk, of the result of a role, and of a button under a pointer."),
        new("--ink", "--surface-3", "A link that looks as a chip does, under a pointer."),
        new("--ink", "--accent-soft", "The figures of a fill of the agent's own, in the tape of the trades."),
        new("--ink", "--good-soft", "The size and the total of a bid in the order book, over the bar of its depth."),
        new("--ink", "--bad-soft", "The size and the total of an ask in the order book, over the bar of its depth."),

        new("--ink-2", "--page", "What a heading is followed by, and a link of the bar."),
        new("--ink-2", "--surface", "The heads of a table, a hint, a label of a figure, the note of the strip, the text of a dialog, and the foot of a narrow screen."),
        new("--ink-2", "--surface-2", "A chip, a pill, a note, and what names the model of a station."),
        new("--ink-2", "--surface-3", "A choice of a segmented control that is not the pressed one."),

        new("--muted", "--page", "The trail above a heading, the count beside \"Agents\" in the bar, and the foot of a page."),
        new("--muted", "--surface", "The axes of a chart, the heads of the order book and of the tape, and the quote asset of a pair."),
        new("--muted", "--surface-2", "A station of the desk that waits, its empty tray, and a field that cannot be typed into."),
        new("--muted", "--paper", "The labels of a ticket."),

        new("--accent", "--page", "A link."),
        new("--accent", "--surface", "A link in a panel, and the screen that is open at the foot of a narrow screen."),
        new("--accent", "--surface-2", "A link in a note, and in the result of a role."),
        new("--accent", "--accent-soft", "A chip of the accent, and what marks a fill of the agent's own in the tape."),

        new("--good-text", "--page", "A figure that rose, outside a panel."),
        new("--good-text", "--surface", "A figure that rose, a price that went up in the strip, and a buy in the tape."),
        new("--good-text", "--surface-2", "A figure that rose, at a station of the desk and in the result of a role."),
        new("--good-text", "--good-soft", "The pill of an agent that runs, a chip of what is good, a form that was taken, and the price of a bid."),
        new("--good-text", "--accent-soft", "The price of a buy of the agent's own, in the tape."),
        new("--good-text", "--paper", "The stamp of a plan that was approved."),

        new("--bad-text", "--page", "A figure that fell, the badge of Live, and the error of a field outside a panel."),
        new("--bad-text", "--surface", "A figure that fell, the error of a field, a button that deletes, and a sell in the tape."),
        new("--bad-text", "--surface-2", "A figure that fell at a station of the desk, and a button that deletes under a pointer."),
        new("--bad-text", "--bad-soft", "The pill of an agent that is halted, a chip of what is bad, the error of a form, the banner of the global halt, and the price of an ask."),
        new("--bad-text", "--accent-soft", "The price of a sell of the agent's own, in the tape."),
        new("--bad-text", "--paper", "The stamp of a plan that was vetoed."),

        new("--warn-text", "--warn-soft", "The pill of an agent that is paused or needs attention, a chip and a note of a warning, and what a form warns of."),

        new("--on-accent", "--accent-fill", "The button that a form is sent by."),
        new("--on-accent", "--bad", "How many notifications are not read, on the bell, and the cross of a station whose role failed."),

        new("--paper-ink", "--paper", "What a ticket says."),
        new("--stamp", "--paper", "The stamp on a ticket."),
        new("--tip-ink", "--tip-bg", "What a chart says of the point that a pointer or the keyboard is at."),
    ];

    /// <summary>
    /// What is drawn in one colour on another and is no text: a sign that tells something. Each
    /// reads with a contrast of <see cref="ForWhatIsDrawn"/> to 1 or more in both themes.
    /// </summary>
    public static readonly IReadOnlyList<TextOn> Drawn =
    [
        new("--on-accent", "--good", "The tick of a station whose role is done, and of a rule of the Risk Guard that passed."),
        new("--on-accent", "--bad", "The cross of a rule of the Risk Guard that failed."),
    ];

    /// <summary>
    /// The pairs that the reference has the colours for and that read with less than text
    /// needs, each with what was measured. No rule of the stylesheet writes text of the one on
    /// the other today. They are written down, and nothing asserts them: a rule that came to
    /// use one would have to change a colour of the reference first.
    /// </summary>
    public static readonly IReadOnlyList<TextOn> NotHeld =
    [
        new("--muted", "--surface-3", "4.36 to 1 on a light page, 4.56 on a dark one. A segmented control writes --ink-2 on it."),
        new("--muted", "--accent-soft", "4.47 to 1 on a light page, 4.44 on a dark one. A chip of the accent writes --accent on it."),
        new("--on-accent", "--good", "3.35 to 1 in both themes: enough for a tick that is drawn, which is all that is on it, and not for text."),
    ];

    /// <summary>The selector of the mark of a model, which mixes its background from the colour of its provider.</summary>
    public const string MarkOfAModel = ".pc";

    /// <summary>
    /// The rules of the stylesheet that show something only in part, each with what it is. Text
    /// that such a rule thins has less contrast than its colours have: so each rule either
    /// names the text that it thins, which is then held to the contrast of text as it is
    /// thinned, or says why nothing holds it. A rule that is not listed fails
    /// <see cref="ThemeStyleTests"/>.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, ShownInPart> InPart = new Dictionary<string, ShownInPart>
    {
        [".stamp"] = new(
            "The stamp on a ticket, through which the ticket shows a little.",
            [("--stamp", "--paper"), ("--good-text", "--paper"), ("--bad-text", "--paper")]),

        [".tip .th"] = new(
            "The time at the head of what a chart says of a point.",
            [("--tip-ink", "--tip-bg")]),

        [".btn[disabled]"] = new(
            "A button that cannot be pressed.",
            [],
            "WCAG 2.1 asks no contrast of a control that is inactive (1.4.3)."),

        [".seg button:disabled"] = new(
            "A choice of a segmented control that cannot be made.",
            [],
            "A control that is inactive, as a button that cannot be pressed."),

        [".btn[aria-disabled=\"true\"]"] = new(
            "The buttons of a dialog while its form is on its way.",
            [],
            "A control that is inactive for that moment: the script of the dialogs says so, and takes it back with the answer."),

        [".st.is-skip"] = new(
            "A station of the desk whose role was not asked in this cycle.",
            [],
            "Reported, and not held: it is the reference's. At 62 percent its name reads with 4.65 to 1 on a light page and 6.13 " +
            "on a dark one, the model under it with 2.88 and 4.19, and what it says in --muted with 2.39 and 2.80. The words " +
            "are those of a station that waits, which reads."),

        [".syncing .mrow"] = new(
            "The rows of the model catalog while it is being synced.",
            [],
            "Reported, and not held: it is the reference's. At 50 percent the name of a model reads with 3.34 to 1 on a light " +
            "page and 4.64 on a dark one, and what is written in --ink-2 with 2.35 and 3.33, for as long as the sync takes. " +
            "The rows are written again when it is done."),
    };
}
