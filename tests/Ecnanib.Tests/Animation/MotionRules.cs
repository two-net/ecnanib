namespace Ecnanib.Tests.Animation;

/// <summary>
/// What moves on the pages, in one place: what goes on for as long as a state lasts, what takes
/// longer than a change of the interface, what a change may change, and the times that the
/// scripts read (FR-ANI-2 to FR-ANI-6). The stylesheet of the pages is the one of the reference
/// design, and what moves in it is the reference's: this file says what it is held to,
/// <c>docs/motion.md</c> explains it, and <see cref="MotionStyleTests"/> holds the stylesheet
/// to it.
/// </summary>
/// <remarks>
/// Everything here is listed by the selector of its rule, as the stylesheet writes it. A rule
/// that moves something and is in none of the lists is a change of the interface, and is held
/// to 150 to 400 milliseconds. To list one here is to decide, where it shows, that it is
/// something else.
/// </remarks>
internal static class MotionRules
{
    /// <summary>The least that a change of the interface takes (FR-ANI-5).</summary>
    public static readonly TimeSpan Shortest = TimeSpan.FromMilliseconds(150);

    /// <summary>The most that a change of the interface takes (FR-ANI-5).</summary>
    public static readonly TimeSpan Longest = TimeSpan.FromMilliseconds(400);

    /// <summary>The most that anything takes which ends: what is listed as longer than a change is over within this.</summary>
    public static readonly TimeSpan LongestOfAll = TimeSpan.FromSeconds(2);

    /// <summary>
    /// The least that one round of what goes on by itself takes: nothing flashes more than
    /// three times per second (FR-ANI-5).
    /// </summary>
    public static readonly TimeSpan ShortestRound = TimeSpan.FromSeconds(1) / 3;

    /// <summary>
    /// The page says of itself that its account moves whatever the device asks: the selector
    /// that the rule for a device which asks for reduced motion begins with (FR-ANI-4).
    /// </summary>
    public const string UnlessFull = ":root:not([data-motion=\"full\"])";

    /// <summary>The page says of itself that its account reduced what moves (FR-ANI-4).</summary>
    public const string Reduced = ":root[data-motion=\"reduce\"]";

    /// <summary>The page says of itself that its tab is in the background: the script of what moves marks it (FR-ANI-6).</summary>
    public const string Hidden = ":root[data-hidden]";

    /// <summary>A part of a page says of itself that it is off the screen: the script of what moves marks it (FR-ANI-6).</summary>
    public const string OffTheScreen = "[data-offscreen]";

    /// <summary>
    /// A part of a page says of itself that its user paused what follows: the server writes it
    /// so, once, and nothing says when a state of it ended (NFR-USA-1).
    /// </summary>
    public const string PausedPart = "[data-live=\"paused\"]";

    /// <summary>
    /// The changes of the interface proper, by the names of their steps: going to a page, a
    /// dialog and what dims the page under it, and a notice that comes and goes. Each takes 150
    /// to 400 milliseconds wherever it is given (FR-ANI-3, FR-ANI-5).
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> OfTheInterface = new Dictionary<string, string>
    {
        ["viewin"] = "The content of a page as the browser goes to it, and the banner of the global halt as it shows.",
        ["modalin"] = "A dialog, and a part that pops up, as it opens.",
        ["fade"] = "What dims the page under a dialog.",
        ["toastin"] = "A notice at the foot of a page as it comes.",
        ["toastout"] = "A notice as it goes.",
    };

    /// <summary>
    /// The controls whose change is one of the interface: none of them, nor a part of one, is
    /// listed as taking longer.
    /// </summary>
    public static readonly IReadOnlyList<string> Controls = [".seg button", ".seg a", ".sw", ".sw::after", ".btn"];

    /// <summary>
    /// What moves for as long as its state lasts, by the selector of its rule, each with the
    /// state that it is of: a state that is live (FR-ANI-5). Each rests in a tab in the
    /// background, and in a part that is off the screen (FR-ANI-6).
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Lasting = new Dictionary<string, string>
    {
        [".spin"] = "Something is being worked on: a sync that runs, a role that is being asked.",
        [".pill.s-running i"] = "An agent that runs: the dot of its pill.",
        [".sk"] = "A value that is on its way: the bar in its place.",
        [".wf.flow"] = "Work that is handed from one station of the desk to the next: the wire between them.",
        [".st.is-work .sti"] = "A role of the team that works: the ring of its station.",
        [".hb"] = "The scheduler as an operator sees it: the dot beside what says that it is healthy.",
        ["main[aria-busy=\"true\"]::before"] = "A page that was asked for and is on its way: the placeholder of the content.",
    };

    /// <summary>
    /// What of <see cref="Lasting"/> rests in a tab in the background alone, with why nothing
    /// says of it that it is off the screen.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> NeverOffTheScreen = new Dictionary<string, string>
    {
        ["main[aria-busy=\"true\"]::before"] =
            "It is drawn at the top of the content, for the seconds that a page is on its way and for --loading-longest at the " +
            "most. The content is no part of a page that is marked as holding something that moves, so nothing marks it as " +
            "off the screen.",
    };

    /// <summary>
    /// What takes longer than a change of the interface, by the selector of its rule, each
    /// with what it is: something of the desk, of a figure, or of a chart, which the reference
    /// design gives its own time. Each ends, within <see cref="LongestOfAll"/>.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Longer = new Dictionary<string, string>
    {
        [".desk .tkw"] = "A ticket travelling from one station of the desk to the next.",
        [".desk .tkw.gone"] = "A ticket leaving the desk.",
        [".ticket.hop"] = "A ticket hopping as it lands on a tray.",
        [".stamp.hit"] = "A stamp coming down on a ticket.",

        [".fl-up"] = "A figure that rose: its background flashes once.",
        [".fl-dn"] = "A figure that fell: its background flashes once.",
        ["[data-changed=\"up\"]"] = "A figure that rose, as the script of what moves marks it.",
        ["[data-changed=\"down\"]"] = "A figure that fell, as the script of what moves marks it.",

        [".dec.fresh>summary"] = "A decision that is new to its list: it is highlighted once.",
        [".pb.sw-in"] = "A prompt that was swapped for another: it is highlighted once.",
        [".mrow.fresh"] = "A model that is new to the catalog: its row is highlighted once.",
        [".rslot.changed"] = "A role that was given another model: it is highlighted once.",
        [".act.fresh"] = "An entry that is new to a list of what happened: it is highlighted once.",
        ["[data-changed=\"swap\"]"] = "A state that changed, as the script of what moves marks it: it is highlighted once.",
        ["[data-entered]"] = "An item that entered a list, as the script of what moves marks it: it is highlighted once.",

        [".chart .draw"] = "A line of a chart drawing itself as the chart is shown.",
        [".xbar i"] = "A bar of a chart growing to its value.",
        [".ring .fg"] = "The ring that counts down to the next cycle, which moves from one second to the next.",
    };

    /// <summary>
    /// What a change and the steps of an animation may change, each with why the page around it
    /// stays where it is (FR-ANI-6): it is painted, and nothing is laid out again for it.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Changed = new Dictionary<string, string>
    {
        ["opacity"] = "How far something shows.",
        ["transform"] = "Where and how large something is drawn, in the room that it has.",
        ["background"] = "The colour behind something.",
        ["background-position"] = "Where the shimmer of a placeholder stands.",
        ["color"] = "The colour of text.",
        ["border-color"] = "The colour of a line around something.",
        ["stroke"] = "The colour of a line that is drawn.",
        ["stroke-dashoffset"] = "How much of a line is drawn.",
    };

    /// <summary>
    /// The rules that change how wide something is, each with why nothing around it moves: a
    /// bar inside a track of a size of its own.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Bars = new Dictionary<string, string>
    {
        [".meter>i"] = "The bar of a meter, inside its track.",
        [".xbar i"] = "A bar of the chart of the strengths, inside its half of the row.",
        [".ob-rb i:first-child"] = "The share of the bids in the order book, inside its track.",
    };

    /// <summary>What such a bar changes.</summary>
    public static readonly IReadOnlyList<string> OfABar = ["width", "flex-basis"];

    /// <summary>The time that a figure counts for (FR-ANI-2): a change, and none where what moves is reduced.</summary>
    public const string FigureChange = "--figure-change";

    /// <summary>
    /// The times that the scripts read from the stylesheet, by their names, each with what it
    /// is and the least and the most that it may be. Each is said once, in <c>:root</c>, and
    /// holds for every device: none of them is something that moves. No script holds a time of
    /// what moves itself.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, (string What, TimeSpan AtLeast, TimeSpan AtMost)> Times =
        new Dictionary<string, (string, TimeSpan, TimeSpan)>
        {
            ["--loading-after"] = (
                "After how long a page that is on its way shows its placeholder: a page that comes sooner flashes none.",
                Shortest, Longest),

            ["--loading-longest"] = (
                "For how long the placeholder stays at the most: a page that never comes gives the content back.",
                TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(15)),

            ["--theme-spread"] = (
                "For how long a theme spreads over the page from the button that chose it: it is the reference's, and longer than a change.",
                Shortest, LongestOfAll),

            ["--typing-rest"] = (
                "After how long without a key a search field sends what was typed into it.",
                Shortest, Longest),

            ["--notice-stays"] = (
                "For how long a notice at the foot of a page stays before it goes.",
                TimeSpan.FromSeconds(3), TimeSpan.FromSeconds(10)),

            ["--notice-leaves"] = (
                "For how long a notice goes: as long as its animation takes, for a page on which nothing moves and no animation ends.",
                Shortest, Longest),

            ["--candle-slide"] = (
                "For how long the candles of a chart slide by one place when a candle closes.",
                Shortest, Longest),

            ["--ticket-leaves"] = (
                "For how long the ticket of a desk leaves it when its cycle has ended: it is the reference's, and longer than a change.",
                Shortest, LongestOfAll),

            ["--typing"] = (
                "For how long what a station of a desk says is written out, from its first letter to its last, when the page wrote it.",
                Shortest, TimeSpan.FromSeconds(2)),

            ["--rule-step"] = (
                "How long after the mark of one rule of the Risk Guard the mark of the next shows what its rule came to, when they came to a desk together.",
                TimeSpan.FromMilliseconds(40), Shortest),
        };
}
