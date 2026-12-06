using System.Text.RegularExpressions;
using Ecnanib.Tests.Legal;

namespace Ecnanib.Tests.Scripts;

/// <summary>What no script of the application says, with why.</summary>
/// <param name="What">What it is, as a failure names it.</param>
/// <param name="Pattern">How the rule finds it in a script.</param>
/// <param name="Why">Why no script has it.</param>
internal sealed record NeverInAScript(string What, string Pattern, string Why);

/// <summary>
/// The scripts of the application, in one place: which there are, and what every one of them
/// is held to. A page works without its scripts: the server writes every page whole, and a
/// script reproduces in the browser what the reference design does there, from what the page
/// wrote. So a script holds no word (NFR-USA-4), writes no markup from text and runs no text as
/// code (NFR-SEC-4), opens no second way to the server and polls nothing (NFR-ARC-6), and keeps
/// nothing on the device (NFR-SEC-1). This file is the source of truth: <c>docs/texts.md</c>,
/// <c>docs/security.md</c>, and <c>docs/motion.md</c> explain the rules, and
/// <see cref="ScriptRuleTests"/> holds every script to them.
/// </summary>
/// <remarks>
/// <para>
/// <b>A script is read as it is written, and none is run.</b> What a script does in a browser
/// is held by <c>AccessibilityBrowserTests</c>, which a run starts when it is told to: see
/// docs/accessibility.md.
/// </para>
/// <para>
/// <b>What the rule on words cannot tell.</b> It looks for what a sentence looks like: words in
/// a row with a capital letter, with a full stop, or three and more. Two words in small
/// letters are also what two names of the stylesheet look like, and one word alone is the name
/// of a key or of an event: neither is found. A person reads the scripts.
/// </para>
/// </remarks>
internal static partial class ScriptRules
{
    /// <summary>The script of the framework, which a page names before the application's own: they listen to it.</summary>
    public const string Framework = "_framework/blazor.web.js";

    /// <summary>
    /// The scripts of the application, by the names of their files in <c>wwwroot</c>, each with
    /// what it is for. <c>App.razor</c> names each on every page, as a module, after the
    /// script of the framework.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> OfTheApplication = new Dictionary<string, string>
    {
        ["motion.js"] =
            "What moves and a stylesheet cannot do alone: a figure that counts, a state that changed, an item that entered a " +
            "list, a page that is on its way, and what rests while nobody sees it. See docs/motion.md.",

        ["session.js"] = "The notice before a session ends. See docs/accounts.md.",

        ["times.js"] = "The time zone of the device, written into the field of a form that asks for it. See docs/times.md.",

        ["shell.js"] =
            "The frame: the theme at once, the notifications that were opened, the widths that follow a figure, the forms " +
            "that only choose what their page shows, and the figure beside a slider. See docs/layout.md.",

        ["overlays.js"] = "What opens over a page: a dialog that asks once more, and a notice that pops up and goes. See docs/layout.md.",

        ["charts.js"] = "The charts of the terminal, drawn from the figures that the page wrote. See docs/agent-screen.md.",

        ["desk.js"] = "The desk of an agent's team: its wires, its ticket, and what a role says as it arrives. See docs/agent-screen.md.",
    };

    /// <summary>
    /// A script that a page may name and need not name yet, with what it is for. Once
    /// <c>App.razor</c> names it, it is held to everything here as the others are.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> MayBeNamed = new Dictionary<string, string>
    {
        ["prefs.js"] = "What the pages of the preferences do in the browser. It is being written.",
    };

    /// <summary>
    /// The scripts that are written beside a component and named by it, each with why. Such a
    /// script stands where its component stands, which may be ahead of the script of the
    /// framework: a module runs after the page is read, whatever its place.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> BesideAComponent = new Dictionary<string, string>
    {
        ["WebUi/Layout/ReconnectModal.razor.js"] =
            "The dialog that rejoins the server: it opens and closes the dialog as the framework says how the connection " +
            "stands, and tries again when its button is pressed. It is the script that the framework's template brings.",
    };

    /// <summary>
    /// The scripts that send something to the server, each with what. No other script calls
    /// <c>fetch</c>, and none of these sends to an address of its own: the page says where, in a
    /// form, a link, or an attribute.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> Sending = new Dictionary<string, string>
    {
        ["session.js"] = "It asks how long the session has left, and says that its user is still there, at the two addresses that the page names.",

        ["shell.js"] = "It sends the form of the theme and the form that marks the notifications as read, each to where the form says.",

        ["overlays.js"] = "It asks for the page of a dialog, at the address of the link that leads there, and sends the form of the dialog as the browser would.",
    };

    /// <summary>What no script says, each with why.</summary>
    public static readonly IReadOnlyList<NeverInAScript> Never =
    [
        new("eval", @"\beval\s*\(", "It runs text as code, which the policy of every answer refuses (NFR-SEC-4)."),
        new("new Function", @"\bnew\s+Function\b", "It runs text as code, as eval does."),
        new("document.write", @"\bdocument\s*\.\s*write(?:ln)?\b", "It writes markup from text into the page."),
        new("innerHTML", @"\binnerHTML\b", "It writes markup from text into the page: text that reached a script would become elements (NFR-SEC-4)."),
        new("outerHTML", @"\bouterHTML\b", "As innerHTML."),
        new("insertAdjacentHTML", @"\binsertAdjacentHTML\b", "As innerHTML."),

        new("XMLHttpRequest", @"\bXMLHttpRequest\b", "A request is made with fetch, by the scripts that are listed to send something."),
        new("WebSocket", @"\bWebSocket\b", "A page has one connection to the server, which the framework makes (NFR-ARC-6)."),
        new("EventSource", @"\bEventSource\b", "As WebSocket: a second channel from the server to the page."),
        new("sendBeacon", @"\bsendBeacon\b", "It sends something as the page is left, which no page does."),
        new("a worker", @"Worker\b", "Code that runs apart from the page, which no page names and no rule here reads."),
        new("import(", @"\bimport\s*\(", "It loads a script that no page names."),
        new("require(", @"\brequire\s*\(", "It loads a script that no page names."),
        new("setInterval", @"\bsetInterval\b", "Nothing is done again and again by a clock: a page that polled would ask every so often for as long as it is open (NFR-ARC-6)."),

        new("a cookie", @"(?i)cookie", "Every cookie is hidden from scripts, and stays so (NFR-SEC-1)."),
        new("localStorage", @"\blocalStorage\b", "A script keeps nothing on the device: what is kept is kept by the server."),
        new("sessionStorage", @"\bsessionStorage\b", "As localStorage."),
        new("indexedDB", @"\bindexedDB\b", "As localStorage."),
    ];

    /// <summary>
    /// The texts with an address in them that a script may hold, each with why: it names
    /// something, and nothing is asked for at it.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> NamesThatLookLikeAddresses = new Dictionary<string, string>
    {
        ["http://www.w3.org/2000/svg"] =
            "The name of what the elements of a drawing are. A script that draws gives it to the browser to make one, and " +
            "nothing is loaded from it.",
    };

    /// <summary>The name of the file of a script, from the address that a page names it at: without the fingerprint of its content.</summary>
    public static string NameOf(string address) => BrandRules.FileOf(address.Split('?')[0]);

    /// <summary>
    /// Whether a text of a script reads as words of a sentence: two or more words in a row of
    /// which one begins with a capital letter, or that the text ends as a sentence does, or
    /// three and more words in a row. A word is letters alone, with a comma or the like after
    /// it at the most: a name of the stylesheet, a selector, an attribute, a content type, and
    /// a function with what it takes each have a sign in them that a word has not.
    /// </summary>
    public static bool ReadsAsWords(string text)
    {
        ArgumentNullException.ThrowIfNull(text);

        var ends = text.TrimEnd() is { Length: > 0 } said && ".!?…".Contains(said[^1], StringComparison.Ordinal);
        var row = 0;
        var capital = false;

        foreach (var part in text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries))
        {
            if (!Word().IsMatch(part))
            {
                row = 0;
                capital = false;

                continue;
            }

            row++;
            capital |= char.IsUpper(part[0]);

            if (row >= 3 || (row == 2 && (capital || ends)))
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>Whether a text of a script is an address: one with a host, or a path of this site.</summary>
    public static bool IsAnAddress(string text)
    {
        ArgumentNullException.ThrowIfNull(text);

        return Path().IsMatch(text) || Host().IsMatch(text);
    }

    // Letters, with an apostrophe inside at the most, and what a sentence puts after a word.
    // Of the single letters only "a" and "I" are words: any other is a name of the code, such
    // as a command of a path that is drawn.
    [GeneratedRegex(@"^(?:[aAI]|\p{L}[\p{L}'’]+)[,;:.!?…]?$")]
    private static partial Regex Word();

    // A slash and a name after it. A slash alone is what a text is split at.
    [GeneratedRegex(@"^/[\w~.-]")]
    private static partial Regex Path();

    // A scheme and two slashes, or two slashes alone, with a host after them.
    [GeneratedRegex(@"(?:^|[a-z][a-z0-9+.-]*:)//[^/\s]")]
    private static partial Regex Host();
}
