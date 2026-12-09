using System.Net;
using System.Text.RegularExpressions;
using Ecnanib.Accounts;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.WebUi;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// The experience screens show the track record of each provider and of each model, filterable
/// by role, market, timeframe, mode, and period, with closed trades, win rate, average R, total
/// R, profit factor, largest drawdown in R, and average holding time (FR-EXP-2). Demo and Live
/// are kept apart (FR-EXP-9, FR-BIN-11): the experience screen is of Demo unless its address
/// asks for Live, and the page of a model that is not told a mode shows Live where there is
/// enough, otherwise Demo, and says which. See "The screens" in docs/experience.md.
/// </summary>
/// <remarks>
/// The file of these tests takes 3 trades as the minimum sample, and damps by 25. The clock
/// stands at the morning of the tests, and the trades were closed before it. What the screen
/// shows of the strength of each model is in <see cref="StrengthPageTests"/>, its recommended
/// team in <see cref="RecommendedTeamPageTests"/>, and its scope of the platform in
/// <see cref="BoardPageTests"/>.
/// </remarks>
public class ExperiencePageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Gemini = "gemini-test-model";

    private const string ByProvider = "The track record of each provider in Demo";
    private const string ByModel = "The track record of each model in Demo";
    private const string ByRole = "The track record of the model in Demo, by the role that it held";

    // What stands for the sign of a loss in a figure of the table of strength: the minus of a
    // figure, and not the hyphen of a word.
    private const string Minus = "−";

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    [Fact]
    public async Task The_screen_shows_the_track_record_of_each_provider_and_of_each_model()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        // A model of Gemini is the Strategist of the first two trades, and a model of Claude
        // holds every other role, and every role of the third.
        var claude = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning, displayName: "Claude Test");
        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        await application.GiveRoleAsync(user.Id, agent, Role.Strategist, Morning, "gemini", Gemini);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-5), resultInR: 2m, holdingSeconds: 3600);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-4), resultInR: -1m, holdingSeconds: 1800);
        await application.GiveTradeAsync(
            user.Id,
            agent,
            Morning.AddHours(-3),
            resultInR: 1.5m,
            holdingSeconds: 7200,
            roles: [.. Enum.GetValues<Role>().Select(role => (role, claude))]);

        // The screen is of one role, and a record counts a trade for the model that held it:
        // here the Market Analyst, which the model of Claude was in all three.
        var page = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst");
        var read = AgentBrowser.Read(page);
        var screen = ExperienceBrowser.Open(page);

        Assert.Contains("<title>Experience</title>", page);
        Assert.Equal("Experience", ExperienceBrowser.Said(Assert.Single(screen.QuerySelectorAll("h1"))));
        Assert.Equal(
            "How each model has performed in each role. Strength is the role’s measure, damped toward zero when the sample is small.",
            ExperienceBrowser.Said(screen.QuerySelector("main .sub")));
        Assert.Contains("Every figure is in R: the amount that was risked on a trade", read);

        // 3 trades that made 2, lost 1, and made 1.5. The total ran 2, 1, 2.5, so it fell by 1
        // at the most.
        Assert.Equal(["Provider", .. ExperienceBrowser.Measures], ExperienceBrowser.ColumnsOf(page, ByProvider));
        Assert.Equal(
            [["Claude", "3", "66.7 percent", "+0.83 R", "+2.5 R", "3.5", "1 R", "1 hour 10 minutes", "None"]],
            ExperienceBrowser.RowsOf(page, ByProvider));

        // Each model by the name that its provider gives it, or by its identifier, with its provider.
        Assert.Equal(["Model", "Provider", .. ExperienceBrowser.Measures], ExperienceBrowser.ColumnsOf(page, ByModel));
        Assert.Equal(
            [["Claude Test", "Claude", "3", "66.7 percent", "+0.83 R", "+2.5 R", "3.5", "1 R", "1 hour 10 minutes", "None"]],
            ExperienceBrowser.RowsOf(page, ByModel));

        // Told no role, the screen is of the Strategist: the model of Gemini in the first two
        // trades, which is a small sample here, and the model of Claude in the third.
        var ofStrategist = await client.PageAsync(ExperienceBrowser.Screen);

        Assert.Equal(
            [
                ["Claude", "1", "100 percent", "+1.5 R", "+1.5 R", "No losing trade", "0 R", "2 hours", "Small sample."],
                ["Gemini", "2", "50 percent", "+0.5 R", "+1 R", "2", "1 R", "45 minutes", "Small sample."],
            ],
            ExperienceBrowser.RowsOf(ofStrategist, ByProvider));
        Assert.Equal(
            [
                ["Claude Test", "Claude", "1", "100 percent", "+1.5 R", "+1.5 R", "No losing trade", "0 R", "2 hours", "Small sample."],
                [Gemini, "Gemini", "2", "50 percent", "+0.5 R", "+1 R", "2", "1 R", "45 minutes", "Small sample."],
            ],
            ExperienceBrowser.RowsOf(ofStrategist, ByModel));

        // It says for whom a trade counts, which trades it counts, and what a record follows.
        Assert.Contains(
            "A trade counts for the model that held the role of Market Analyst when its position was opened, and for the provider of that model.",
            read);
        Assert.Contains(
            "A trade counts for the model that held the role of Strategist when its position was opened",
            AgentBrowser.Read(ofStrategist));
        Assert.Contains("Counted are the trades of all time.", read);
        Assert.Contains("When you delete an agent, its positions are deleted with it, and its trades leave the record.", read);

        // And it leads to the lessons, to the catalog, and to the agents.
        Assert.Equal(
            [("Lessons from closed trades", "/experience/lessons"), ("Model catalog", "/catalog"), ("Your agents", "/agents")],
            screen.QuerySelectorAll("main .stack > .row > a").Select(link => (ExperienceBrowser.Said(link), link.GetAttribute("href")!)));
    }

    [Fact]
    public async Task A_screen_with_no_trade_says_so_and_has_no_table()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var page = await client.PageAsync(ExperienceBrowser.Screen);
        var read = AgentBrowser.Read(page);
        var screen = ExperienceBrowser.Open(page);

        // It is of Demo, which its user chose, and which its segment says. It has no badge: a
        // badge is of an agent.
        Assert.Equal([("Demo", "/experience?mode=demo", true), ("Live", "/experience?mode=live", false)], ExperienceBrowser.SegmentOf(screen, "x-mode"));
        Assert.DoesNotContain(AgentBrowser.Badge(TradingMode.Demo), page);

        // Each panel says that it has nothing, in place of its table.
        Assert.Equal(2, Regex.Count(read, "No closed trade is counted here in Demo\\."));
        Assert.Equal(
            2,
            Regex.Count(read, "Nothing is measured here in Demo yet: no call of an analyst is scored, no plan is executed, and no vetoed plan has a result\\."));
        Assert.DoesNotContain("<table", page);
        Assert.DoesNotContain("role=\"note\"", page);

        // The choices are there all the same: of the market and the timeframe, and of the period.
        Assert.Equal(2, screen.QuerySelectorAll("main form[method='get'][action='/experience'][data-auto]").Length);

        // A user with no agent is led to the form of one, and has no button to press.
        Assert.Equal("Create an agent to see a recommended team.", ExperienceBrowser.Said(screen.QuerySelector("#x-team")));
        Assert.Equal("/agents/new", screen.QuerySelector("#x-team a")!.GetAttribute("href"));
        Assert.Null(screen.QuerySelector("#x-agent"));
        Assert.True(screen.QuerySelector("#x-apply")!.HasAttribute("disabled"));
        Assert.Empty(screen.QuerySelectorAll("main form[method='post']"));
    }

    [Fact]
    public async Task The_screen_is_of_what_its_address_says_and_each_choice_is_a_link_that_keeps_the_others()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Swing");

        // With nothing said: the Strategist, the user's own samples, and the mode that was
        // chosen last on the device, which is Live where none was. A choice that is the usual
        // one is not in an address, and neither is a mode that the address did not say. The
        // choice of the mode is two links that each say theirs.
        var usual = ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen));

        Assert.Equal(
            [
                ("Market Analyst", "/experience?role=market-analyst", false),
                ("Sentiment Analyst", "/experience?role=sentiment-analyst", false),
                ("Strategist", "/experience", true),
                ("Risk Manager", "/experience?role=risk-manager", false),
            ],
            ExperienceBrowser.SegmentOf(usual, "x-role"));
        Assert.Equal([("Platform", "/experience?scope=platform", false), ("You", "/experience", true)], ExperienceBrowser.SegmentOf(usual, "x-scope"));
        Assert.Equal([("Demo", "/experience?mode=demo", false), ("Live", "/experience?mode=live", true)], ExperienceBrowser.SegmentOf(usual, "x-mode"));
        Assert.Equal("Strength as Strategist", ExperienceBrowser.Said(usual.QuerySelector("#x-h")));

        // Each segment says what it chooses among, to a screen reader as well.
        Assert.Equal(
            ["Mode", "Role", "Scope"],
            usual.QuerySelectorAll("main .seg[role='group']").Select(segment => segment.GetAttribute("aria-label")));

        // With everything said, each link changes its own choice, and keeps every other.
        var address = $"/experience?role=risk-manager&scope=platform&mode=live&market=futures&tf=4H&agent={agent}&period=90";
        var chosen = ExperienceBrowser.Open(await client.PageAsync(address));

        Assert.Equal(
            [
                ("Market Analyst", $"/experience?role=market-analyst&scope=platform&mode=live&market=futures&tf=4H&agent={agent}&period=90", false),
                ("Sentiment Analyst", $"/experience?role=sentiment-analyst&scope=platform&mode=live&market=futures&tf=4H&agent={agent}&period=90", false),
                ("Strategist", $"/experience?scope=platform&mode=live&market=futures&tf=4H&agent={agent}&period=90", false),
                ("Risk Manager", address, true),
            ],
            ExperienceBrowser.SegmentOf(chosen, "x-role"));
        Assert.Equal(
            [
                ("Platform", address, true),
                ("You", $"/experience?role=risk-manager&mode=live&market=futures&tf=4H&agent={agent}&period=90", false),
            ],
            ExperienceBrowser.SegmentOf(chosen, "x-scope"));
        Assert.Equal(
            [
                ("Demo", $"/experience?role=risk-manager&scope=platform&mode=demo&market=futures&tf=4H&agent={agent}&period=90", false),
                ("Live", address, true),
            ],
            ExperienceBrowser.SegmentOf(chosen, "x-mode"));
        Assert.Equal("Strength as Risk Manager", ExperienceBrowser.Said(chosen.QuerySelector("#x-h")));

        // A screen that was asked for in a mode keeps it in every link, whichever it is: the
        // screen stays in the mode that its user is looking at.
        var ofDemo = ExperienceBrowser.Open(await client.PageAsync("/experience?mode=demo"));

        Assert.Equal(
            [
                ("Market Analyst", "/experience?role=market-analyst&mode=demo", false),
                ("Sentiment Analyst", "/experience?role=sentiment-analyst&mode=demo", false),
                ("Strategist", "/experience?mode=demo", true),
                ("Risk Manager", "/experience?role=risk-manager&mode=demo", false),
            ],
            ExperienceBrowser.SegmentOf(ofDemo, "x-role"));
        Assert.Equal(
            [("Platform", "/experience?scope=platform&mode=demo", false), ("You", "/experience?mode=demo", true)],
            ExperienceBrowser.SegmentOf(ofDemo, "x-scope"));
        Assert.Equal([("Demo", "/experience?mode=demo", true), ("Live", "/experience?mode=live", false)], ExperienceBrowser.SegmentOf(ofDemo, "x-mode"));

        // The agent of the address is the one that is chosen, by the name that its user gave it.
        Assert.Equal("Swing", ExperienceBrowser.Said(chosen.QuerySelector("#x-agent option[selected]")));
        Assert.Equal(agent.ToString(), chosen.QuerySelector("#x-agent option[selected]")!.GetAttribute("value"));
    }

    [Fact]
    public async Task Without_a_mode_in_its_address_the_screen_is_of_Live_until_its_user_chooses_and_then_of_the_mode_that_was_chosen_last_here_or_on_the_dashboard()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);

        // The mode that a screen says it is of, with the choice at its head.
        static string ModeOf(string page) =>
            Assert.Single(ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(page), "x-mode"), choice => choice.Shown).Says;

        static string ModeOfDashboard(string page) =>
            ExperienceBrowser.Said(Assert.Single(ExperienceBrowser.Open(page).QuerySelectorAll("nav#d-mode a[aria-current='page']")));

        // A device that has chosen nothing: the screen opens in Live, in each scope.
        Assert.Equal("Live", ModeOf(await client.PageAsync(ExperienceBrowser.Screen)));
        Assert.Equal("Live", ModeOf(await client.PageAsync(ExperienceBrowser.Platform)));

        // Its user chooses Demo, with the segment. From then on the screen is of Demo where its
        // address says no mode, whatever else the address says, and its links say none either.
        Assert.Equal("Demo", ModeOf(await client.PageAsync($"{ExperienceBrowser.Screen}?mode=demo")));

        foreach (var address in new[] { ExperienceBrowser.Screen, ExperienceBrowser.Platform, $"{ExperienceBrowser.Screen}?role=risk-manager&market=spot" })
        {
            Assert.Equal("Demo", ModeOf(await client.PageAsync(address)));
        }

        Assert.Contains(
            ("Risk Manager", "/experience?role=risk-manager", false),
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen)), "x-role"));

        // The choice is of the device, and of both screens that have it: the dashboard opens in
        // Demo too, and what is chosen there is what this screen opens in.
        Assert.Equal("Demo", ModeOfDashboard(await client.PageAsync(WebUiModule.DashboardPath)));
        Assert.Equal("Live", ModeOfDashboard(await client.PageAsync($"{WebUiModule.DashboardPath}?mode=live")));
        Assert.Equal("Live", ModeOf(await client.PageAsync(ExperienceBrowser.Screen)));

        // The page of a model chooses nothing: its mode is a filter of that page, which a rule
        // chooses where none is said (FR-EXP-9).
        await client.PageAsync($"{ExperienceBrowser.ModelPage(model)}?mode=demo");

        Assert.Equal("Live", ModeOf(await client.PageAsync(ExperienceBrowser.Screen)));

        // An address of a mode that there is not chooses nothing either.
        using (var none = await client.GetAsync($"{ExperienceBrowser.Screen}?mode=both", TestContext.Current.CancellationToken))
        {
            Assert.Equal(HttpStatusCode.NotFound, none.StatusCode);
        }

        Assert.Equal("Live", ModeOf(await client.PageAsync(ExperienceBrowser.Screen)));

        // On another device the same user has chosen nothing.
        await client.PageAsync($"{ExperienceBrowser.Screen}?mode=demo");

        using var elsewhere = application.CreateClient();
        await elsewhere.SignInAsync(Ada);

        Assert.Equal("Live", ModeOf(await elsewhere.PageAsync(ExperienceBrowser.Screen)));
        Assert.Equal("Demo", ModeOf(await client.PageAsync(ExperienceBrowser.Screen)));
    }

    [Fact]
    public async Task Each_model_leads_to_its_page_with_the_same_filter_and_the_page_leads_back()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-5), resultInR: 2m);

        // Where the name of a model leads on a screen, in the order of the screen: in the table
        // of its strength, in the table of its record, and in the table of its strength scores.
        static IReadOnlyList<string> LinksOf(string page, Guid model) =>
        [
            .. ExperienceBrowser.Open(page)
                .QuerySelectorAll($"main a[href^='/experience/models/{model}']")
                .Select(link => $"{ExperienceBrowser.Said(link)}: {link.GetAttribute("href")}"),
        ];

        // With nothing chosen, a link names the mode that the screen shows, which the page of a
        // model would otherwise choose for itself.
        var named = $"{StoredAgentRows.TeamModel}: /experience/models/{model}?mode=demo";

        Assert.Equal([named, named, named], LinksOf(await client.PageAsync(ExperienceBrowser.Screen), model));

        // With a choice, the link keeps it, but for the role: the page of a model says every role.
        var filtered = await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager&market=spot&tf=1H&mode=demo&period=30");
        var kept = $"{StoredAgentRows.TeamModel}: /experience/models/{model}?market=spot&tf=1H&mode=demo&period=30";

        Assert.Equal([kept, kept, kept], LinksOf(filtered, model));

        var ofModel = await client.PageAsync($"{ExperienceBrowser.ModelPage(model)}?market=spot&tf=1H&mode=demo&period=30");

        // The page of a model leads back to the experience screen, with the same filter, where
        // the head of a page says where it is among the others, and to the catalog. The mode is
        // of the filter, so the address says it, whichever it is.
        Assert.Contains("<a href=\"/experience?mode=demo&amp;market=spot&amp;tf=1H&amp;period=30\">Experience</a>", ofModel);
        Assert.Contains(
            "<a href=\"/experience?mode=live&amp;market=spot&amp;tf=1H&amp;period=30\">Experience</a>",
            await client.PageAsync($"{ExperienceBrowser.ModelPage(model)}?market=spot&tf=1H&mode=live&period=30"));
        Assert.Matches("<a [^>]*href=\"/catalog\"[^>]*>Back to the model catalog</a>", ofModel);

        // Each leads to the other mode with the same filter: the screen with its segment, and
        // the page of a model with a link that names the mode as a word.
        Assert.Equal(
            [
                ("Demo", "/experience?role=risk-manager&mode=demo&market=spot&tf=1H&period=30", true),
                ("Live", "/experience?role=risk-manager&mode=live&market=spot&tf=1H&period=30", false),
            ],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(filtered), "x-mode"));
        Assert.Contains(
            $"<a href=\"/experience/models/{model}?market=spot&amp;tf=1H&amp;mode=live&amp;period=30\">Show your results in Live, with 0 closed trades</a>",
            ofModel);
    }

    [Theory]
    [InlineData("mode=both")]
    [InlineData("mode=Live")]
    [InlineData("mode=1")]
    [InlineData("market=1")]
    [InlineData("market=Spot")]
    [InlineData("tf=1h")]
    [InlineData("tf=OneHour")]
    [InlineData("period=31")]
    [InlineData("period=0")]
    [InlineData("period=all")]
    [InlineData("role=Strategist")]
    [InlineData("role=2")]
    [InlineData("mode=demo&mode=live")]
    [InlineData("mode=demo&mode=demo")]
    [InlineData("market=spot&period=7&mode=demo%20")]
    public async Task An_address_that_names_a_choice_which_there_is_not_is_not_found(string query)
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);

        foreach (var path in new[] { ExperienceBrowser.Screen, ExperienceBrowser.ModelPage(model) })
        {
            using var answer = await client.GetAsync($"{path}?{query}", TestContext.Current.CancellationToken);

            // Nothing else is shown in its place: neither Demo for a mode that there is not, nor
            // every trade for a period that there is not.
            Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
            Assert.DoesNotContain("Strength", await answer.Content.ReadAsStringAsync(TestContext.Current.CancellationToken));
        }
    }

    [Theory]
    [InlineData("scope=both")]
    [InlineData("scope=own")]
    [InlineData("scope=Platform")]
    [InlineData("scope=you&scope=platform")]
    [InlineData("role=any")]
    [InlineData("agent=1")]
    [InlineData("agent=swing")]

    // The id of no agent, and an id that is written in another way than a page writes one.
    [InlineData("agent=0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b")]
    [InlineData("agent=0193a1b2c3d47e5f8a9b0c1d2e3f4a5b")]
    public async Task An_address_of_the_screen_that_names_a_scope_or_an_agent_which_there_is_not_is_not_found(string query)
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Swing");

        using var answer = await client.GetAsync($"{ExperienceBrowser.Screen}?{query}", TestContext.Current.CancellationToken);

        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
        Assert.DoesNotContain("Strength", await answer.Content.ReadAsStringAsync(TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task A_choice_that_is_left_empty_is_not_made_and_the_forms_start_from_the_choices_of_the_address()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);

        static string[] Chosen(string page, params string[] names) => [.. names.Select(name => ExperienceBrowser.ChosenIn(page, name))];

        // What a form of a screen carries along beside its own choices, each as "name=value".
        static IReadOnlyList<string> Carried(AngleSharp.Dom.IDocument screen, string form) =>
        [
            .. screen.QuerySelectorAll($"{form} input[type='hidden']:not([name='__RequestVerificationToken'])")
                .Select(field => $"{field.GetAttribute("name")}={field.GetAttribute("value")}"),
        ];

        // The forms send every choice, also one that was left as it starts: that is no choice.
        var empty = await client.PageAsync($"{ExperienceBrowser.Screen}?role=&scope=&mode=&market=&tf=&agent=&period=");
        var usual = ExperienceBrowser.Open(empty);

        Assert.Equal(["", "", ""], Chosen(empty, "market", "tf", "period"));
        Assert.Equal("Strength as Strategist", ExperienceBrowser.Said(usual.QuerySelector("#x-h")));
        Assert.Equal([("Demo", "/experience?mode=demo", true), ("Live", "/experience?mode=live", false)], ExperienceBrowser.SegmentOf(usual, "x-mode"));
        Assert.Contains("Counted are the trades of all time.", empty);
        Assert.Empty(Carried(usual, "main div.xh > form"));
        Assert.Empty(Carried(usual, "main form.xh"));

        // Each asks for the screen by an address, so that nothing is changed by it: when a
        // choice changes where scripts run, and with its button where they do not.
        Assert.All(
            usual.QuerySelectorAll("main div.xh > form, main form.xh"),
            form =>
            {
                Assert.Equal(("get", "/experience", true), (form.GetAttribute("method"), form.GetAttribute("action"), form.HasAttribute("data-auto")));
                Assert.Matches("<noscript><button [^>]*type=\"submit\"[^>]*>Show</button></noscript>", form.InnerHtml);
            });
        Assert.Equal(2, usual.QuerySelectorAll("main div.xh > form, main form.xh").Length);

        // Every choice has a name that a screen reader says.
        Assert.Equal(
            ["Market", "Timeframe", "Period"],
            usual.QuerySelectorAll("main label.visually-hidden").Select(ExperienceBrowser.Said));

        var address = $"{ExperienceBrowser.Screen}?role=risk-manager&scope=you&mode=live&market=futures&tf=4H&period=90";
        var chosen = await client.PageAsync(address);
        var made = ExperienceBrowser.Open(chosen);

        Assert.Equal(["futures", "4H", "90"], Chosen(chosen, "market", "tf", "period"));
        Assert.Equal("Strength as Risk Manager", ExperienceBrowser.Said(made.QuerySelector("#x-h")));
        Assert.Contains("Counted are the trades that were closed since 19 August 2026, 09:20 UTC.", chosen);
        Assert.Contains("A trade counts for the model that held the role of Risk Manager when its position was opened", chosen);

        // A form carries the choices that are not its own, so that one that is made in it
        // leaves the others as they are. The scope of the user is the usual one, and is not said.
        Assert.Equal(["role=risk-manager", "mode=live", "period=90"], Carried(made, "main div.xh > form"));
        Assert.Equal(["role=risk-manager", "mode=live", "market=futures", "tf=4H"], Carried(made, "main form.xh"));

        // What each choice offers: every market, every timeframe, and every period.
        Assert.Equal(["", "spot", "futures"], ExperienceBrowser.ChoicesOf(chosen, "market"));
        Assert.Equal(["", "15m", "1H", "4H", "1D"], ExperienceBrowser.ChoicesOf(chosen, "tf"));
        Assert.Equal(["", "7", "30", "90", "365"], ExperienceBrowser.ChoicesOf(chosen, "period"));
        Assert.Equal(
            ["All markets", "Spot", "Futures", "All timeframes", "15m", "1H", "4H", "1D"],
            made.QuerySelectorAll("#x-mk option, #x-tf option").Select(ExperienceBrowser.Said));

        // The page of a model has a form of its own, with a choice of the mode and none of a role.
        var ofModel = await client.PageAsync($"{ExperienceBrowser.ModelPage(model)}?market=futures&tf=15m&mode=demo&period=7");

        Assert.Matches($"<form [^>]*method=\"get\" action=\"/experience/models/{model}\" data-auto", ofModel);
        Assert.Matches("<noscript><button [^>]*type=\"submit\"[^>]*>Show</button></noscript>", ofModel);
        Assert.Equal(["futures", "15m", "demo", "7"], Chosen(ofModel, "market", "tf", "mode", "period"));
        Assert.Equal(["", "demo", "live"], ExperienceBrowser.ChoicesOf(ofModel, "mode"));
        Assert.DoesNotContain("name=\"role\"", ofModel);

        // What an address says besides is not a choice of the screen, and is not gone by.
        Assert.Equal(["", "", ""], Chosen(await client.PageAsync($"{ExperienceBrowser.Screen}?sort=total"), "market", "tf", "period"));
    }

    [Fact]
    public async Task The_page_of_a_model_shows_its_record_in_any_role_and_in_each_role()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The model of Claude is both analysts and the Risk Manager of the first trade, and the
        // Strategist as well of the second.
        var claude = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning, displayName: "Claude Test");
        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var gemini = await application.GiveRoleAsync(user.Id, agent, Role.Strategist, Morning, "gemini", Gemini);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-5), resultInR: 2m, holdingSeconds: 90_000);
        await application.GiveRoleAsync(user.Id, agent, Role.Strategist, Morning, "claude", StoredAgentRows.TeamModel);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-4), resultInR: -0.5m, holdingSeconds: 93_600, complete: false);

        var page = await client.PageAsync(ExperienceBrowser.ModelPage(claude));
        var read = AgentBrowser.Read(page);

        Assert.Contains("<title>Experience of Claude Test</title>", page);
        Assert.Matches($@"<h1>Experience of Claude Test</h1>\s*{Regex.Escape(ExperienceBrowser.Badge(TradingMode.Demo))}", page);
        Assert.Contains("A model of Claude, which names it <code>claude-test-model</code>.", read);
        Assert.Contains("A trade counts for this model when the model held a role of the team as the position was opened.", read);

        Assert.Equal(["Role", .. ExperienceBrowser.Measures], ExperienceBrowser.ColumnsOf(page, ByRole));
        Assert.Equal(
            [
                ["Any role", "2", "50 percent", "+0.75 R", "+1.5 R", "4", "0.5 R", "1 day 1 hour", "Small sample. 1 result is an estimate."],
                ["Market Analyst", "2", "50 percent", "+0.75 R", "+1.5 R", "4", "0.5 R", "1 day 1 hour", "Small sample. 1 result is an estimate."],
                ["Sentiment Analyst", "2", "50 percent", "+0.75 R", "+1.5 R", "4", "0.5 R", "1 day 1 hour", "Small sample. 1 result is an estimate."],
                ["Strategist", "1", "0 percent", "-0.5 R", "-0.5 R", "0", "0.5 R", "1 day 2 hours", "Small sample. 1 result is an estimate."],
                ["Risk Manager", "2", "50 percent", "+0.75 R", "+1.5 R", "4", "0.5 R", "1 day 1 hour", "Small sample. 1 result is an estimate."],
            ],
            ExperienceBrowser.RowsOf(page, ByRole));
        Assert.Contains("A result is an estimate when not all of it is what Binance said", read);

        // A role that the model never held says so, and no measure: there is nothing to measure.
        Assert.Equal(
            [
                ["Any role", "1", "100 percent", "+2 R", "+2 R", "No losing trade", "0 R", "1 day 1 hour", "Small sample."],
                ["Market Analyst", "0", "No closed trade is counted."],
                ["Sentiment Analyst", "0", "No closed trade is counted."],
                ["Strategist", "1", "100 percent", "+2 R", "+2 R", "No losing trade", "0 R", "1 day 1 hour", "Small sample."],
                ["Risk Manager", "0", "No closed trade is counted."],
            ],
            ExperienceBrowser.RowsOf(await client.PageAsync(ExperienceBrowser.ModelPage(gemini)), ByRole));
    }

    [Fact]
    public async Task The_page_of_a_model_that_no_trade_of_the_user_counts_for_says_so()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-5), resultInR: 2m);
        var unused = await application.GiveModelAsync("grok", "grok-test-model", Morning);

        // The catalog links every model to its page, so the page is there, and says that it has
        // nothing to show: it is not "not found".
        var page = await client.PageAsync(ExperienceBrowser.ModelPage(unused));
        var read = AgentBrowser.Read(page);

        Assert.Contains("<title>Experience of grok-test-model</title>", page);
        Assert.Contains("Nothing is recorded here about how this model has traded for you in Demo.", read);
        Assert.DoesNotContain("<table", page);
        Assert.Contains("Status in the catalog: Active", read);
        Assert.Matches("<a [^>]*href=\"/catalog\"[^>]*>Back to the model catalog</a>", page);
    }

    [Fact]
    public async Task A_user_sees_nothing_of_the_trades_of_another_user_with_the_same_model()
    {
        using var application = Application();
        using var adasBrowser = application.CreateClient();
        using var gracesBrowser = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        await adasBrowser.SignInAsync(Ada);
        await adasBrowser.ChoosesAsync(TradingMode.Demo);
        await gracesBrowser.SignInAsync(Grace);
        await gracesBrowser.ChoosesAsync(TradingMode.Demo);

        // Both use the same model, which the catalog has once, for everyone.
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);
        var adas = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2));
        await application.GiveTradeAsync(ada.Id, adas, Morning.AddHours(-5), resultInR: 2m);

        var graces = new List<Guid>();

        foreach (var hour in Enumerable.Range(1, 4))
        {
            graces.Add(await application.GiveAgentAsync(grace.Id, Morning.AddDays(-2), name: $"Agent {hour}", symbol: $"COIN{hour}USDT"));
            await application.GiveTradeAsync(grace.Id, graces[^1], Morning.AddHours(-hour), resultInR: -1m);
        }

        static string[] TradesAndTotals(IReadOnlyList<string[]> rows) => [.. rows.Select(row => $"{row[^8]} {row[^5]}")];

        var adasScreen = await adasBrowser.PageAsync(ExperienceBrowser.Screen);
        var gracesScreen = await gracesBrowser.PageAsync(ExperienceBrowser.Screen);

        // On the screen each sees the record of their own trades, and the strength that their
        // own trades give the model: one trade is no sample to go by, and four that lost 1 R
        // each leave 4 of 29 of that.
        Assert.Equal(["1 +2 R"], TradesAndTotals(ExperienceBrowser.RowsOf(adasScreen, ByModel)));
        Assert.Equal(["4 -4 R"], TradesAndTotals(ExperienceBrowser.RowsOf(gracesScreen, ByModel)));
        Assert.Equal(
            [[StoredAgentRows.TeamModel, "1", "Not enough data", "1", "100%", "+2.00R"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(adasScreen)));
        Assert.Equal(
            [[StoredAgentRows.TeamModel, "4", $"{Minus}1.00R average", string.Empty, $"{Minus}0.14", "4", "0%", $"{Minus}1.00R"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(gracesScreen)));

        // And the agents that each can choose are their own.
        Assert.Equal(
            ["Choose an agent", "Seeded"],
            ExperienceBrowser.Open(adasScreen).QuerySelectorAll("#x-agent option").Select(ExperienceBrowser.Said));
        Assert.Equal(
            ["Choose an agent", "Agent 1", "Agent 2", "Agent 3", "Agent 4"],
            ExperienceBrowser.Open(gracesScreen).QuerySelectorAll("#x-agent option").Select(ExperienceBrowser.Said));

        // An address that names the agent of another user is not found, like one that names none.
        using (var others = await adasBrowser.GetAsync($"{ExperienceBrowser.Screen}?agent={graces[0]}", TestContext.Current.CancellationToken))
        {
            Assert.Equal(HttpStatusCode.NotFound, others.StatusCode);
            Assert.DoesNotContain("Agent 1", await others.Content.ReadAsStringAsync(TestContext.Current.CancellationToken));
        }

        Assert.Contains("Recommended team", await adasBrowser.PageAsync($"{ExperienceBrowser.Screen}?agent={adas}"));

        // On the page of the model, which has one address for both, as well.
        var adasRecord = ExperienceBrowser.RowsOf(await adasBrowser.PageAsync(ExperienceBrowser.ModelPage(model)), ByRole);
        var gracesRecord = ExperienceBrowser.RowsOf(await gracesBrowser.PageAsync(ExperienceBrowser.ModelPage(model)), ByRole);

        Assert.All(TradesAndTotals(adasRecord), row => Assert.Equal("1 +2 R", row));
        Assert.All(TradesAndTotals(gracesRecord), row => Assert.Equal("4 -4 R", row));
    }

    [Fact]
    public async Task Demo_results_are_shown_as_Demo_and_Live_as_Live_and_never_together()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-9), resultInR: 1m);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-8), resultInR: 1.5m);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-7), resultInR: -3m, mode: TradingMode.Live);

        static string Totals(string page, TradingMode mode) =>
            string.Join(' ', ExperienceBrowser.RowsOf(page, $"The track record of each provider in {mode}").Select(row => $"{row[1]}: {row[4]}"));

        const string screen = ExperienceBrowser.Screen;

        // The screen is of Demo, told so, and told nothing once Demo was chosen, and leads to
        // each mode with its segment.
        foreach (var address in new[] { $"{screen}?mode=demo", screen })
        {
            var demo = await client.PageAsync(address);

            Assert.Equal(
                [("Demo", $"{screen}?mode=demo", true), ("Live", $"{screen}?mode=live", false)],
                ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(demo), "x-mode"));
            Assert.Contains("Results in Demo and results in Live are never added up.", demo);

            // What was made in Demo is not set off against what was lost in Live: two plans are
            // too few to go by, and say so.
            Assert.Equal("2: +2.5 R", Totals(demo, TradingMode.Demo));
            Assert.Equal(
                [[StoredAgentRows.TeamModel, "2", "Not enough data", "2", "100%", "+1.25R"]],
                ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(demo)));
            Assert.False(ExperienceBrowser.HasTable(demo, "The track record of each provider in Live"));
            Assert.False(ExperienceBrowser.HasTable(demo, "The strength of each model as Strategist in Live"));
            Assert.True(ExperienceBrowser.HasTable(demo, "The strength of each model as Strategist in Demo"));
        }

        var live = await client.PageAsync($"{screen}?mode=live");

        Assert.Equal(
            [("Demo", $"{screen}?mode=demo", false), ("Live", $"{screen}?mode=live", true)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(live), "x-mode"));
        Assert.Equal("1: -3 R", Totals(live, TradingMode.Live));
        Assert.Equal(
            [[StoredAgentRows.TeamModel, "1", "Not enough data", "1", "0%", $"{Minus}3.00R"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(live)));
        Assert.False(ExperienceBrowser.HasTable(live, "The track record of each provider in Demo"));
        Assert.False(ExperienceBrowser.HasTable(live, "The strength of each model as Strategist in Demo"));

        // The page of a model shows a mode with its badge at its heading, and leads to the
        // other, which it names as a word: the page has one badge.
        var path = ExperienceBrowser.ModelPage(model);
        var ofDemo = await client.PageAsync($"{path}?mode=demo");

        Assert.Matches(BadgeAtHeading(TradingMode.Demo), ofDemo);
        Assert.Contains("These are your results in Demo, which you chose. Results in Demo and results in Live are never added up.", ofDemo);
        Assert.DoesNotContain(ExperienceBrowser.Badge(TradingMode.Live), ofDemo);
        Assert.Contains($"<a href=\"{path}?mode=live\">Show your results in Live, with 1 closed trade</a>", ofDemo);

        var ofLive = await client.PageAsync($"{path}?mode=live");

        Assert.Matches(BadgeAtHeading(TradingMode.Live), ofLive);
        Assert.Contains("These are your results in Live, which you chose. ", ofLive);
        Assert.DoesNotContain(ExperienceBrowser.Badge(TradingMode.Demo), ofLive);
        Assert.Contains($"<a href=\"{path}?mode=demo\">Show your results in Demo, with 2 closed trades</a>", ofLive);

        // Told none, it shows Demo, because Live has fewer trades than are enough, and says so.
        var chosen = await client.PageAsync(path);

        Assert.Matches(BadgeAtHeading(TradingMode.Demo), chosen);
        Assert.Contains("These are your results in Demo: with 1 closed trade, Live has fewer than the 3 that are enough to go by.", chosen);
        Assert.DoesNotContain(ExperienceBrowser.Badge(TradingMode.Live), chosen);

        // With enough trades in Live, the page of a model that is told no mode shows Live, and
        // says why.
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-6), resultInR: 1m, mode: TradingMode.Live);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-5), resultInR: 1m, mode: TradingMode.Live);

        chosen = await client.PageAsync(path);

        Assert.Matches(BadgeAtHeading(TradingMode.Live), chosen);
        Assert.Contains("These are your results in Live: with 3 closed trades, Live has the 3 that are enough to go by.", chosen);
        Assert.Contains($"<a href=\"{path}?mode=demo\">Show your results in Demo, with 2 closed trades</a>", chosen);
        Assert.DoesNotContain(ExperienceBrowser.Badge(TradingMode.Demo), chosen);

        // The screen chooses no mode by that rule: it shows the one that it is asked for, and
        // Demo still when it is asked for Demo. Three plans in Live lost a third of an R on
        // average, of which 3 of 28 are left.
        Assert.Equal("2: +2.5 R", Totals(await client.PageAsync($"{screen}?mode=demo"), TradingMode.Demo));

        live = await client.PageAsync($"{screen}?mode=live");

        Assert.Equal("3: -1 R", Totals(live, TradingMode.Live));
        Assert.Equal(
            [[StoredAgentRows.TeamModel, "3", $"{Minus}0.33R average", string.Empty, $"{Minus}0.04", "3", "67%", $"{Minus}0.33R"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(live)));
    }

    [Fact]
    public async Task Trades_that_are_not_counted_are_said_and_a_result_that_is_an_estimate_is_marked()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);

        foreach (var hour in Enumerable.Range(1, 3))
        {
            await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-10 - hour), resultInR: 1m);
        }

        // A position that was liquidated: its result is an estimate, and it is counted.
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-9), resultInR: -4.126m, complete: false);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-8), resultInR: -1m, complete: false);

        // Two whose results are not recorded yet, and one whose result says no R.
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-3), recorded: false);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-2), recorded: false);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-1), resultInR: null);

        foreach (var (path, caption) in new[] { (ExperienceBrowser.Screen, ByProvider), (ExperienceBrowser.ModelPage(model), ByRole) })
        {
            var page = await client.PageAsync(path);
            var row = ExperienceBrowser.RowsOf(page, caption)[0];

            // Five trades are counted, with the two estimates: a loss says its sign, and a figure
            // has two decimal places at the most.
            Assert.Equal(["5", "60 percent", "-0.43 R", "-2.13 R", "0.59", "5.13 R", "1 hour", "2 results are estimates."], row[^8..]);

            // Each as a note of the page, which a screen reader is told is one.
            Assert.Equal(
                [
                    "2 closed trades are not counted yet: their results are recorded some minutes after the close.",
                    "1 closed trade is not counted: what was risked on it is not known, so its result has no R.",
                ],
                NotesOn(page));
        }
    }

    /// <summary>The badge of the mode that the page of a model shows, at its heading: beside the heading, where the head of a page has it.</summary>
    private static string BadgeAtHeading(TradingMode mode) => $@"</h1>\s*{Regex.Escape(ExperienceBrowser.Badge(mode))}";

    /// <summary>What a page notes, in the order that it has its notes in, each as a person reads it.</summary>
    private static IReadOnlyList<string> NotesOn(string page) =>
    [
        .. Regex.Matches(page, "<(p|div)\\b[^>]*role=\"note\"[^>]*>(.*?)</\\1>", RegexOptions.Singleline)
            .Select(note => Regex.Replace(note.Groups[2].Value, "<svg.*?</svg>", string.Empty, RegexOptions.Singleline))
            .Select(note => AgentBrowser.Read(Regex.Replace(note, "<[^>]+>", string.Empty).Trim())),
    ];

    [Fact]
    public async Task What_a_provider_wrote_is_shown_as_text_and_never_as_markup()
    {
        const string name = "<img/src=x/onerror=alert(1)>";

        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), team: false);
        var model = await application.GiveModelAsync("claude", "claude-named-model", Morning, displayName: name);
        await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-1), resultInR: 1m, roles: [(Role.Strategist, model)]);

        foreach (var path in new[] { ExperienceBrowser.Screen, ExperienceBrowser.ModelPage(model) })
        {
            var page = await client.PageAsync(path);

            Assert.DoesNotContain("<img", page);
            Assert.Contains(name, AgentBrowser.Read(page));
        }

        // The name is on the screen where a model is named: in the table of its strength, with
        // its mark, in the table of its record, and in the table of its strength scores.
        var screen = ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen));

        Assert.Equal(name, Assert.Single(ExperienceBrowser.StrengthsOn(screen))[0]);
        Assert.Equal(name, screen.QuerySelector("main [aria-labelledby='x-h'] .pc")!.GetAttribute("aria-label"));
        Assert.Empty(screen.QuerySelectorAll("main img"));
    }

    [Fact]
    public async Task The_bar_at_the_top_leads_a_signed_in_user_to_the_experience_screen()
    {
        // The layout marks its elements for its own styles, so the link carries more than its address.
        const string link = "<a href=\"/experience\"[^>]*>Experience</a>";

        using var application = Application();
        using var client = application.CreateClient();

        // A visitor could not open it, and is not shown the way.
        Assert.DoesNotMatch(link, await client.PageAsync("/"));

        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        Assert.Matches(link, await client.PageAsync("/"));
        Assert.Matches(link, await client.PageAsync("/account"));
        Assert.Matches(link, await client.PageAsync(ExperienceBrowser.Screen));
    }

    [Theory]
    [InlineData("/experience")]
    [InlineData("/experience?mode=live&period=30")]
    [InlineData("/experience?scope=platform")]
    public async Task A_visitor_who_opens_the_screen_is_sent_to_sign_in(string page)
    {
        using var application = Application();
        using var client = application.CreateClient();

        var (address, shown) = await client.OpenAsync(page);

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(page)}", address);
        Assert.Contains("<h1>Sign in</h1>", shown);
    }

    /// <summary>The application, with a minimum sample that a test reaches with a few trades.</summary>
    private static AccountsApplication Application() =>
        AgentsApplication.With(new StandInMarketData(), new TestClock(Morning), settings: file => file.With("Experience:MinSamples", 3));
}
