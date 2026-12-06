namespace Ecnanib.Tests.Accessibility;

/// <summary>
/// What the stylesheets are held to for whoever uses a keyboard, in one place (NFR-USA-1): what
/// shows where the keyboard is, what it is drawn on, and the few places that show nothing. This
/// file is the source of truth for the stylesheets, as <see cref="AccessibilityRules"/> is for
/// the markup of the screens: <c>docs/themes.md</c> explains the colours, and
/// <see cref="AccessibilityStyleTests"/> holds the stylesheets to it.
/// </summary>
internal static class AccessibilityStyleRules
{
    /// <summary>The colour of the themes that the outline of the focus is drawn in: the accent of the reference design.</summary>
    public const string Outline = "--accent";

    /// <summary>The least that the outline is wide, in pixels, so that it shows around every control (WCAG 2.4.7).</summary>
    public const double LeastWidth = 2;

    /// <summary>What WCAG 2.1 AA asks of what shows where the keyboard is, against what it is drawn on (1.4.11).</summary>
    public const double ForWhatIsDrawn = 3;

    /// <summary>
    /// The colours of the themes that a control stands on, each with what it is: the outline
    /// is drawn a little outside its control, on one of these, and reads on each in both themes.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Surfaces = new Dictionary<string, string>
    {
        ["--page"] = "The page itself: the bar, the head of a page, and the foot.",
        ["--surface"] = "A panel, the strip, a dialog, a part that pops up, and the navigation at the foot of a narrow screen.",
        ["--surface-2"] = "A station of the desk, a note, and the result of a role.",
    };

    /// <summary>
    /// The selectors that take the outline of the focus away, each with why: the content and
    /// its heading, which the page gives the focus and which are no controls. Everything else
    /// that has the focus of the keyboard shows it.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> WithoutOutline = new Dictionary<string, string>
    {
        ["#view"] =
            "The content, by its id, as the reference design has it. It takes the focus from the link past the bar: it is " +
            "where the focus is put, and no control.",

        ["main:focus"] =
            "The content again, as an element: the same rule for a page whose content has another id, or none.",

        ["h1:focus"] =
            "The heading takes the focus as a page opens, so that a screen reader starts at it. It is where the focus is " +
            "put, and no control: nothing is done there, and the next key leaves it.",
    };
}
