using System.Text.RegularExpressions;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// What a test looks for on a page that asks once more, and on a record of an agent: a link by
/// where it leads and what it says, a button by what it says, a field by its id. Each is a
/// pattern, which holds whatever else the tag says: how it looks is the stylesheet's, and no
/// test of a flow is about it.
/// </summary>
internal static class DialogMarkup
{
    /// <summary>
    /// The content of a page, without the frame that every page stands in: the bar, the strip,
    /// what the bar opens, and the foot have headings, forms, and links of their own.
    /// </summary>
    public static string ContentOf(string page)
    {
        var content = Regex.Match(page, "<main[^>]*>(.*)</main>", RegexOptions.Singleline);
        Assert.True(content.Success, $"The page has no content:{Environment.NewLine}{page}");

        return content.Groups[1].Value;
    }

    /// <summary>A link that leads to an address and says a text.</summary>
    public static string Link(string href, string text) =>
        $"<a (?:[^>]* )?href=\"{Regex.Escape(href)}\"[^>]*>{Regex.Escape(text)}</a>";

    /// <summary>A button that sends its form and says a text.</summary>
    public static string Button(string text) =>
        $"<button (?:[^>]* )?type=\"submit\"[^>]*>{Regex.Escape(text)}</button>";

    /// <summary>The label of a field, by the id of the field, with what it says.</summary>
    public static string Label(string field, string text) =>
        $"<label (?:[^>]* )?for=\"{Regex.Escape(field)}\"[^>]*>{Regex.Escape(text)}</label>";

    /// <summary>The heading of a page, with what it says: a page has one.</summary>
    public static string Heading(string text) => $"<h1(?: [^>]*)?>{Regex.Escape(text)}</h1>";

    /// <summary>What a page says in place of a form that it does not have, as a state of the page.</summary>
    public static string Status(string text) => $"<p (?:[^>]* )?role=\"status\"[^>]*>{Regex.Escape(text)}</p>";

    /// <summary>What a page says to a form that it did not take.</summary>
    public static string Error(string text) => $"<p (?:[^>]* )?role=\"alert\"[^>]*>{Regex.Escape(text)}</p>";

    /// <summary>
    /// The badge of a mode where it is seen before anything else of a page of an agent (FR-UI-3):
    /// beside the heading, or first under it, after the word that names it. Under the heading
    /// of a page that asks once more stands its form, whose first part says the mode.
    /// </summary>
    /// <param name="badge">The badge, as a page writes it: <see cref="AgentBrowser.Badge"/>.</param>
    public static string BadgeAfterHeading(string badge) =>
        $@"</h1>\s*(?:(?:<(?:form|input|div)[^>]*>\s*)*<p>Mode: )?{Regex.Escape(badge)}";
}
