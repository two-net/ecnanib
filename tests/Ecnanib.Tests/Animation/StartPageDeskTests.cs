using System.Net;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Legal;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Pages;
using Ecnanib.WebUi.Pages.Agents;

namespace Ecnanib.Tests.Animation;

/// <summary>
/// The public landing page presents the four-provider team with an illustration (FR-ANI-7): the
/// start page shows the desk of the team of a new agent, as the screen of an agent draws a
/// desk, each role with the provider that the configuration file gives it (FR-TEAM-2,
/// FR-TEAM-3), by the name that the catalog has for the provider. A provider is named as text,
/// with the mark that the pages give it, only to say which it is, and the page carries no logo
/// (NFR-LEG-4). See docs/motion.md and docs/layout.md.
/// </summary>
/// <remarks>
/// None of these tests drives a browser. What is held here is what a browser is sent: the desk
/// as it stands, complete, with what each station is there for in words. The wires between the
/// stations are drawn by the script of the desk, where the stations stand on a screen.
/// </remarks>
public partial class StartPageDeskTests
{
    private const string Ada = "ada@example.com";

    [Fact]
    public async Task The_start_page_presents_the_team_of_a_new_agent_at_its_desk()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();

        var page = Parse(await visitor.PageAsync("/"));
        var desk = Assert.Single(page.QuerySelectorAll("main .desk[data-desk]"));

        // Six stations, in the order that a cycle goes through them: the two analysts, the
        // Strategist, the Risk Manager, the Risk Guard, and the exchange.
        var stations = desk.QuerySelectorAll(".st");

        Assert.Equal(["MA", "SA", "ST", "RM", "RG", "EX"], stations.Select(station => station.GetAttribute("data-r")));
        Assert.Equal(
            ["Market Analyst", "Sentiment Analyst", "Strategist", "Risk Manager", "Risk Guard", "Exchange"],
            stations.Select(station => station.QuerySelector(".st-n")!.TextContent));

        // Each role says the provider that the configuration file of the tests gives it, by the
        // name that the catalog has for it, and its job as the form of an agent says it.
        Assert.Equal(
            ["A model of Claude", "A model of Grok", "A model of GPT", "A model of Gemini", "Fixed rules, not AI", "Binance Spot and Futures"],
            stations.Select(station => station.QuerySelector(".st-id > span:last-child")!.TextContent));
        Assert.Equal(
            Roles.Select(role => AgentPages.Describe(role).Job).Append(HomePages.RiskGuardJob).Append(HomePages.ExchangeJob),
            stations.Select(station => station.QuerySelector(".st-out")!.TextContent));

        // Every station is as it stands once a cycle has gone through, and says so in a word too.
        Assert.All(stations, station => Assert.Equal("st is-done", station.ClassName));
        Assert.All(stations, station => Assert.Equal("done", station.QuerySelector(".st-h .visually-hidden")!.TextContent));

        // The page has one heading for it, says under it how a cycle goes, in words, and says
        // what is at stake after that.
        var content = page.QuerySelector("main")!.TextContent;

        Assert.Equal(HomePages.Headline, page.QuerySelector("main h1")!.TextContent);
        Assert.True(content.IndexOf(HomePages.Lede, StringComparison.Ordinal) < content.IndexOf(HomePages.TeamHeading, StringComparison.Ordinal));
        Assert.True(content.IndexOf(HomePages.TeamHeading, StringComparison.Ordinal) < content.IndexOf(HomePages.CycleExplained, StringComparison.Ordinal));
        Assert.True(content.IndexOf(HomePages.CycleExplained, StringComparison.Ordinal) < content.IndexOf(HomePages.Risk, StringComparison.Ordinal));

        // And the desk of a new agent is of the start page alone.
        Assert.Empty(Parse(await visitor.PageAsync(SessionAuthentication.SignInPath)).QuerySelectorAll(".desk"));
        Assert.Empty(Parse(await visitor.PageAsync(WebUiModule.RegisterPath)).QuerySelectorAll(".desk"));
    }

    [Fact]
    public async Task The_desk_follows_the_configuration_file_and_names_a_provider_as_the_catalog_does()
    {
        // A file that gives two roles to one provider, which nothing keeps it from.
        using var application = new AccountsApplication(settings: file => file
            .With("Trading:DefaultRoles:MarketAnalyst", "Gemini")
            .With("Trading:DefaultRoles:Strategist", "Claude"));
        using var visitor = application.CreateClient();

        Assert.Equal(
            ["A model of Gemini", "A model of Grok", "A model of Claude", "A model of Gemini"],
            ModelsOn(Parse(await visitor.PageAsync("/"))));

        // The name is the one of the row of the provider, and no text of the page's own.
        application.Database.Execute("UPDATE ai_providers SET display_name = 'Gemini of the test' WHERE code = 'gemini'");

        Assert.Equal(
            ["A model of Gemini of the test", "A model of Grok", "A model of Claude", "A model of Gemini of the test"],
            ModelsOn(Parse(await visitor.PageAsync("/"))));
    }

    [Fact]
    public async Task A_provider_is_named_as_text_with_the_mark_of_the_pages_and_the_page_carries_no_logo()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();

        var text = await visitor.PageAsync("/");
        var page = Parse(text);
        var desk = Assert.Single(page.QuerySelectorAll("main .desk[data-desk]"));

        // No picture is on the page: an official logo is used only where the terms of its brand
        // allow it, and none is used at all (NFR-LEG-4). What the page draws is its own.
        Assert.Empty(page.QuerySelectorAll("img, picture, object, embed, canvas, video, audio, iframe, image, use"));

        // The mark of a model is two letters of its provider, named by the model in words: for
        // a pointer that rests on it and for a screen reader alike.
        var marks = desk.QuerySelectorAll(".pc");

        Assert.Equal(["claude", "grok", "gpt", "gemini"], marks.Select(mark => mark.GetAttribute("data-p")));
        Assert.Equal(["Cl", "Gk", "Gp", "Ge"], marks.Select(mark => mark.TextContent));
        Assert.All(marks, mark => Assert.Equal("img", mark.GetAttribute("role")));
        Assert.Equal(ModelsOn(page), marks.Select(mark => mark.GetAttribute("aria-label")));

        // The page names the providers and no company behind one, and says nothing that would
        // have a provider or the exchange stand behind the service. The words are the ones that
        // BrandRules holds every text of the application to: here they are looked for in what
        // the page is sent, which holds the names that the catalog has for the providers too.
        Assert.DoesNotMatch(BrandRules.Says(), WebUtility.HtmlDecode(Content().Match(text).Value));
    }

    [Fact]
    public async Task The_desk_says_that_it_moves_and_carries_no_style_no_script_and_nothing_to_click()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();

        var page = Parse(await visitor.PageAsync("/"));
        var desk = Assert.Single(page.QuerySelectorAll("main .deskw"));

        // The desk says that something of it moves, which is what has the script of the pages
        // say when it is off the screen. What moves, and that it rests then, is in the
        // stylesheet: the page carries no style and no script for it.
        Assert.True(desk.HasAttribute("data-moves"));
        Assert.Empty(desk.QuerySelectorAll("[style], style, script"));

        // No ticket lies on the desk of a new agent, and its one tray says so.
        Assert.Equal(string.Empty, desk.QuerySelector(".tkw")!.GetAttribute("data-at"));
        Assert.Equal("No ticket on the desk", desk.QuerySelector(".dock-at")!.TextContent);

        // Nothing of it takes a click or a key, so nothing that moves holds one up (FR-ANI-5).
        Assert.Empty(desk.QuerySelectorAll("a, button, input, select, textarea, details, form, [tabindex]"));
    }

    [Fact]
    public async Task A_user_is_shown_it_too_with_the_way_to_the_dashboard()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        // A visitor is led to register and to sign in.
        var asVisitor = Parse(await visitor.PageAsync("/"));

        Assert.Equal(
            [(WebUiModule.RegisterPath, "Create an account"), (SessionAuthentication.SignInPath, "Sign in")],
            asVisitor.QuerySelectorAll("main .hero .row a").Select(link => (link.GetAttribute("href")!, link.TextContent)));

        // A user who has no agent yet is led to the dashboard, and to create one. The desk is the same.
        var page = Parse(await user.PageAsync("/"));

        Assert.Equal(
            [(WebUiModule.DashboardPath, "Open the dashboard"), (WebUiModule.NewAgentPath, "Create an agent")],
            page.QuerySelectorAll("main .hero .row a").Select(link => (link.GetAttribute("href")!, link.TextContent)));
        Assert.Equal(ModelsOn(asVisitor), ModelsOn(page));

        // The four ways into the service, each with what it holds.
        Assert.Equal(
            [WebUiModule.AgentsPath, WebUiModule.MarketsPath, WebUiModule.ExperiencePath, WebUiModule.CatalogPath],
            page.QuerySelectorAll("main .tryg a.try").Select(card => card.GetAttribute("href")));
    }

    private static readonly Role[] Roles = [Role.MarketAnalyst, Role.SentimentAnalyst, Role.Strategist, Role.RiskManager];

    /// <summary>A page as the browser reads it.</summary>
    private static IDocument Parse(string page) => new HtmlParser().ParseDocument(page);

    /// <summary>Whose model fills each role on the desk of a page, in the order of the roles.</summary>
    private static IEnumerable<string> ModelsOn(IDocument page) =>
        page.QuerySelectorAll("main .desk .st")
            .Take(Roles.Length)
            .Select(station => station.QuerySelector(".st-id > span:last-child")!.TextContent);

    [GeneratedRegex("<main.*?</main>", RegexOptions.Singleline)]
    private static partial Regex Content();
}
