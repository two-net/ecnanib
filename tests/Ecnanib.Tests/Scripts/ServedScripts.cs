using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Logging;

namespace Ecnanib.Tests.Scripts;

/// <summary>A script as a page names it.</summary>
/// <param name="Address">The address that the page names it at, with the fingerprint of its content.</param>
/// <param name="IsModule">Whether the page names it as a module, which runs once the page is read.</param>
/// <param name="At">Where in the page its tag begins.</param>
internal sealed record NamedScript(string Address, bool IsModule, int At)
{
    /// <summary>The name of its file: see <see cref="ScriptRules.NameOf"/>.</summary>
    public string Name => ScriptRules.NameOf(Address);
}

/// <summary>A script of the application, as the application serves it.</summary>
/// <param name="Name">The name of its file.</param>
/// <param name="Read">What it does, and the texts that it holds.</param>
internal sealed record ServedScript(string Name, ReadScript Read);

/// <summary>
/// The scripts that a page names, as the application serves them, for the tests that hold them
/// to <see cref="ScriptRules"/>, and for the tests of the stylesheets that ask what a script
/// reads of a stylesheet. None of them runs a script.
/// </summary>
internal static partial class ServedScripts
{
    /// <summary>
    /// Every script of the application that the start page names, as the application serves
    /// it: all but the script of the framework. <see cref="ScriptRuleTests"/> holds every page
    /// to naming the same ones.
    /// </summary>
    public static async Task<IReadOnlyList<ServedScript>> AllAsync()
    {
        // The application as it is, on the database that the tests share: a script is a file,
        // and nothing of it is stored.
        using var application = new LoggedApplication(LoggedApplication.Settings());
        using var client = application.CreateClient();

        var scripts = new List<ServedScript>();

        foreach (var named in NamedBy(await client.PageAsync("/")).Where(named => named.Name != ScriptRules.Framework))
        {
            scripts.Add(new ServedScript(
                named.Name,
                ScriptText.Read(await client.GetStringAsync(named.Address, TestContext.Current.CancellationToken))));
        }

        return scripts;
    }

    /// <summary>The scripts that a page names as files, in the order that it names them in.</summary>
    public static IReadOnlyList<NamedScript> NamedBy(string page) =>
    [
        .. Tag().Matches(WithoutComments(page))
            .Select(tag => (Tag: tag, Source: Source().Match(tag.Groups["attributes"].Value)))
            .Where(script => script.Source.Success)
            .Select(script => new NamedScript(
                script.Source.Groups[1].Value,
                Module().IsMatch(script.Tag.Groups["attributes"].Value),
                script.Tag.Index)),
    ];

    /// <summary>The scripts that are written into a page, each as its tag opens.</summary>
    public static IReadOnlyList<string> WrittenInto(string page) =>
    [
        .. Tag().Matches(WithoutComments(page))
            .Where(tag => !Source().IsMatch(tag.Groups["attributes"].Value))
            .Select(tag => tag.Value),
    ];

    // Without the comments, which the framework fills with state that a browser does not run.
    private static string WithoutComments(string page) => Comment().Replace(page, match => new string(' ', match.Length));

    [GeneratedRegex("<!--.*?-->", RegexOptions.Singleline)]
    private static partial Regex Comment();

    [GeneratedRegex("<script\\b(?<attributes>[^>]*)>", RegexOptions.IgnoreCase)]
    private static partial Regex Tag();

    [GeneratedRegex("\\bsrc\\s*=\\s*\"([^\"]*)\"", RegexOptions.IgnoreCase)]
    private static partial Regex Source();

    [GeneratedRegex("\\btype\\s*=\\s*\"module\"", RegexOptions.IgnoreCase)]
    private static partial Regex Module();
}
