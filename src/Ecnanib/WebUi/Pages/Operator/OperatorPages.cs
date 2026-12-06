namespace Ecnanib.WebUi.Pages.Operator;

/// <summary>
/// The texts that frame the operator status screen, and those of the page of the global halt,
/// in one place (NFR-USA-4). The screen has a route and a place in the navigation of an operator
/// (FR-UI-2). What it shows has its texts in <see cref="OperatorStatusPages"/> (FR-OPS-2). It
/// does nothing itself: it leads to the pages on which an operator does something, of which the
/// global halt is one (FR-OPS-3). See "Operators" in docs/ownership.md.
/// </summary>
public static class OperatorPages
{
    /// <summary>The name of the form that switches the global halt on.</summary>
    public const string HaltOnForm = "halt-on";

    /// <summary>The name of the form that switches the global halt off.</summary>
    public const string HaltOffForm = "halt-off";

    /// <summary>What the screen is for, and whom, under its heading.</summary>
    public static string ForOperators =>
        "System status and safety controls. Operators are the users listed in the configuration file.";

    /// <summary>
    /// That the screen only shows, said under its readings: nothing of it is an action, so
    /// nothing of it is recorded, and what an operator does is on the pages that it leads to
    /// (FR-OPS-5).
    /// </summary>
    public static string OnlyShows =>
        "This screen shows nothing of any user, and changes nothing itself. What an operator does is on a page of its own, which records it.";

    /// <summary>The text of the link that leads from the operator status screen to the page of the global halt.</summary>
    public static string HaltTitle => "Global halt";

    /// <summary>
    /// What the page of the global halt asks while the halt is off: its title in the browser,
    /// and its heading.
    /// </summary>
    public static string HaltOnTitle => "Turn on the global halt?";

    /// <summary>What the page asks while the halt is on: its title in the browser, and its heading.</summary>
    public static string HaltOffTitle => "Turn off the global halt?";

    /// <summary>What turning the halt on does, said under the question.</summary>
    public static string HaltOnAsked =>
        "No agent will open a new position until you turn it off. Open positions stay managed and protected.";

    /// <summary>
    /// What the global halt does while it is on, in the words that a rejected plan is explained
    /// with: said over what turning it off does.
    /// </summary>
    public static string HaltExplained =>
        "While the global halt is on, no agent opens a new position. Open positions are still managed and protected.";

    /// <summary>
    /// Whom the halt acts on, said before the button: it is no setting of the operator's own
    /// agents, and it reaches those that trade with real money.
    /// </summary>
    public static string HaltActsOnEveryone =>
        "The halt acts on the agents of every user, and on those in Live, which trade with real money.";

    /// <summary>That the halt is off, as the page says it over what switching it on does.</summary>
    public static string HaltIsOff => "The global halt is off. Agents open positions as their teams decide.";

    /// <summary>That the halt is on, and since when, as the page says it over what switching it off does.</summary>
    /// <param name="since">When the halt was switched on.</param>
    /// <param name="times">How the page writes a time for whoever reads it.</param>
    public static string HaltIsOn(DateTimeOffset since, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return $"The global halt is on, since {times.At(since)}.";
    }

    /// <summary>What switching the halt on does, and what it does not, before the button.</summary>
    public static string HaltOnMeans =>
        "Switching it on holds at once. A plan that opens a position is rejected, and an entry order that still rests on " +
        "the exchange is taken off within a minute. It closes no position, and it stops no agent.";

    /// <summary>What switching the halt off does, before the button.</summary>
    public static string HaltOffMeans => "Switching it off lets agents open positions again, from their next decision on.";

    /// <summary>The text of the button that switches the halt on.</summary>
    public static string HaltOn => "Turn on the halt";

    /// <summary>The text of the button that switches the halt off.</summary>
    public static string HaltOff => "Turn off the halt";

    /// <summary>
    /// The text of the link that leaves the page of the halt with nothing switched: it leads
    /// back to the operator status screen.
    /// </summary>
    public static string Cancel => "Cancel";

    /// <summary>That a switch is recorded, said under what is asked (FR-OPS-5).</summary>
    public static string HaltRecorded => "Each switch is recorded in the audit trail, with who made it and when.";

    /// <summary>What the page that follows says once, in a notice, after the halt was switched on.</summary>
    public static string HaltSwitchedOn => "Global halt is on";

    /// <summary>What that notice adds: what the halt stops.</summary>
    public static string HaltSwitchedOnMeans => "New entries are blocked for every agent.";

    /// <summary>What the page that follows says once, in a notice, after the halt was switched off.</summary>
    public static string HaltSwitchedOff => "Global halt is off";

    /// <summary>What that notice adds: what agents do again.</summary>
    public static string HaltSwitchedOffMeans => "Agents can open positions again.";
}
