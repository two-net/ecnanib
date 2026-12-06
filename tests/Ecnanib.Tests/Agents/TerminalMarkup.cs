using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// What a test reads of the screen of an agent: its head with the state and the controls, the
/// parts of its records by their addresses, and the changes of its state. A page is read as a
/// document, by what its parts are called and what they say: how they look is the stylesheet's,
/// and no test of a flow is about it. See docs/agent-screen.md.
/// </summary>
internal static partial class TerminalMarkup
{
    /// <summary>The words of the parts of the records in an address, in the order of their tabs. The decisions have none.</summary>
    public static readonly IReadOnlyList<string> Tabs = ["orders", "order-history", "trades", "performance", "prompts", "lessons", "changes"];

    /// <summary>A page as a document.</summary>
    public static IDocument Open(string markup) => new HtmlParser().ParseDocument(markup);

    /// <summary>What an element says, as it is read: its text, with every run of white space as one space.</summary>
    public static string Said(IElement? element) =>
        element is null ? string.Empty : Spaces().Replace(element.TextContent, " ").Trim();

    /// <summary>The address of the screen of an agent at a part of its records: <c>orders</c>, <c>changes</c>.</summary>
    public static string Tab(Guid agentId, string word) => $"{AgentBrowser.AgentStatePage(agentId)}?tab={word}";

    /// <summary>The state of the agent, as the label beside its name says it.</summary>
    public static string StateOn(IDocument page) => Said(page.QuerySelector("#a-head .pill"));

    /// <summary>
    /// The line under the name of the agent, which says why the agent is in its state, with
    /// whatever else it says of the state: a test holds the sentence that it is about.
    /// </summary>
    public static string WhyOn(IDocument page) => Said(page.QuerySelector("#a-head .sub"));

    /// <summary>The badge of the mode of the agent, as the word beside its name.</summary>
    public static string ModeOn(IDocument page) => Said(page.QuerySelector("#a-head .mode"));

    /// <summary>
    /// The controls of the head, in the order of the page, each with what it says, what it is,
    /// and where it leads: a form of the page by its name, a link that opens a page which asks
    /// once more, or a link.
    /// </summary>
    public static IReadOnlyList<Control> ControlsOn(IDocument page) =>
    [
        .. page.QuerySelectorAll("#a-head .acts > form, #a-head .acts > a").Select(control => control.LocalName == "form"
            ? new Control(
                Said(control.QuerySelector("button[type='submit']")),
                ControlKind.Form,
                control.QuerySelector("input[name='_handler']")?.GetAttribute("value") ?? string.Empty)
            : new Control(
                Said(control),
                control.HasAttribute("data-modal") ? ControlKind.AsksFirst : ControlKind.Link,
                control.GetAttribute("href") ?? string.Empty)),
    ];

    /// <summary>What the page says to a form that it did not take: each paragraph, each item, and each link of it, in order.</summary>
    public static IReadOnlyList<string> RefusalOn(IDocument page) =>
        [.. page.QuerySelectorAll("main .form-error[role='alert'] > p, main .form-error[role='alert'] li").Select(Said)];

    /// <summary>
    /// What the screen says first of what the service told its user about the agent, and they
    /// have not read: each by what it is about, with when it was said and what it says, in order.
    /// </summary>
    public static IReadOnlyList<(string About, string Says)> ToldOn(IDocument page) =>
        [.. page.QuerySelectorAll("main ul.notifications > li").Select(told => (Said(told.QuerySelector("b")), Said(told.QuerySelector(".fine"))))];

    /// <summary>The changes of the state that a page lists, in its order: when, the mode, the state, and why.</summary>
    public static IReadOnlyList<Change> ChangesOn(IDocument page)
    {
        var table = page.QuerySelector("#a-tab table");

        Assert.True(
            table is not null && Said(table.QuerySelector("caption")) == "State changes",
            $"The page lists no changes of a state:{Environment.NewLine}{page.QuerySelector("main")?.OuterHtml}");

        return
        [
            .. table.QuerySelectorAll("tbody tr").Select(row =>
            {
                var cells = row.QuerySelectorAll("td");

                return new Change(Said(row.QuerySelector("th[scope='row']")), Said(cells[0]), Said(cells[1]), Said(cells[2]));
            }),
        ];
    }

    /// <summary>The rows of a table of the records, in its order, each with the cell that names it first.</summary>
    public static IReadOnlyList<IReadOnlyList<string>> RowsOf(IDocument page) =>
    [
        .. page.QuerySelectorAll("#a-tab table tbody tr").Select(row => (IReadOnlyList<string>)[.. row.QuerySelectorAll("th, td").Select(Said)]),
    ];

    /// <summary>The headings of the columns of that table.</summary>
    public static IReadOnlyList<string> ColumnsOf(IDocument page) => [.. page.QuerySelectorAll("#a-tab table thead th").Select(Said)];

    /// <summary>
    /// The stations of the desk on a page, or in a part of one, in the order that they stand
    /// in: which station, its name, the model of a role or what a station that is no role says
    /// in its place, what it does as a word, and what it says.
    /// </summary>
    public static IReadOnlyList<Station> StationsOn(IParentNode page) =>
    [
        .. page.QuerySelectorAll(".desk .st").Select(station => new Station(
            station.GetAttribute("data-r") ?? string.Empty,
            Said(station.QuerySelector(".st-n")),
            Said(station.QuerySelector(".st-id > span:last-child")),
            Said(station.QuerySelector(".st-h .visually-hidden")),
            Said(station.QuerySelector(".st-out")))),
    ];

    /// <summary>What the line beside the heading of the desk says: what the team does now.</summary>
    public static string DeskLineOn(IParentNode page) => Said(page.QuerySelector("#a-cyc > span"));

    /// <summary>
    /// What an element says without the marks of models in it: the two letters of a mark are
    /// no word of what stands beside them, and a screen reader is told the model in their place.
    /// </summary>
    public static string SaidBesideMarks(IElement? element)
    {
        if (element is null)
        {
            return string.Empty;
        }

        var copy = (IElement)element.Clone();

        foreach (var mark in copy.QuerySelectorAll(".pc, .chip"))
        {
            mark.Remove();
        }

        return Said(copy);
    }

    /// <summary>The names and the values of a list of figures, in its order.</summary>
    public static IReadOnlyList<(string Name, string Value)> FiguresOf(IElement? list) =>
        list is null
            ? []
            : [.. list.QuerySelectorAll("dt").Zip(list.QuerySelectorAll("dd"), (name, value) => (Said(name), Said(value)))];

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();
}

/// <summary>What a control of the head of the screen is.</summary>
internal enum ControlKind
{
    /// <summary>A form of the page, which one press sends.</summary>
    Form,

    /// <summary>A link to a page that asks once more, which opens over the screen.</summary>
    AsksFirst,

    /// <summary>A link to another page.</summary>
    Link,
}

/// <summary>A control of the head of the screen of an agent.</summary>
/// <param name="Says">What it says.</param>
/// <param name="Kind">What it is.</param>
/// <param name="Target">The name of its form, or where its link leads.</param>
internal sealed record Control(string Says, ControlKind Kind, string Target);

/// <summary>A station of the desk, as a page writes it.</summary>
/// <param name="Code">Which station: <c>MA</c>, <c>SA</c>, <c>ST</c>, <c>RM</c>, <c>RG</c>, or <c>EX</c>.</param>
/// <param name="Name">Its name.</param>
/// <param name="Who">The model of a role, or what a station that is no role says in its place.</param>
/// <param name="State">What it does, as the word that a screen reader is told.</param>
/// <param name="Says">What it says.</param>
internal sealed record Station(string Code, string Name, string Who, string State, string Says);

/// <summary>A change of the state of an agent, as its screen lists it.</summary>
/// <param name="When">When it happened.</param>
/// <param name="Mode">The mode that it happened in, as its badge says it.</param>
/// <param name="State">The state that the agent came to.</param>
/// <param name="Why">Why.</param>
internal sealed record Change(string When, string Mode, string State, string Why);
