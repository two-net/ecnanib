using System.Net;
using System.Text.Json;
using System.Text.RegularExpressions;
using Ecnanib.Accounts;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// The platform-wide board shows the same track record aggregated across all users, and a slice
/// only when enough users and trades contribute. It exposes no user identity, balance, or
/// individual trade, and a user opts out of contributing there (FR-EXP-10). It is the scope
/// "Platform" of the experience screen, which shows the strength of each model across users as
/// well, held to the same rule. See "The platform-wide board" and "The scope of the platform" in
/// docs/experience.md.
/// </summary>
/// <remarks>
/// The file of these tests takes 3 users and 6 trades as what must contribute, 3 trades as the
/// minimum sample, and damps by 25. The clock stands at the morning of the tests, and the trades
/// were closed before it.
/// </remarks>
public class BoardPageTests
{
    private const string Ada = "ada@example.com";

    private const string Board = ExperienceBrowser.Platform;
    private const string Former = "/experience/board";
    private const string Gemini = "gemini-test-model";

    private const string ByProvider = "The track record of each provider across all users in Demo";
    private const string ByModel = "The track record of each model across all users in Demo";
    private const string Strengths = "The strength of each model as Strategist across all users in Demo";
    private const string Slices = "The strength score of each model in each role across all users in Demo";

    private const string LeaveForm = "leave-board";
    private const string ReturnForm = "return-to-board";

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_scope_shows_the_track_record_and_the_strength_of_each_model_across_all_users()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        // Three other users, each with two trades of one team: those of the first made 2 R each,
        // those of the second lost 1 R each, and those of the third made 1.5 R each. Ada, who
        // reads the board, has no trade.
        var team = BoardContributors.TeamOf(await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning, displayName: "Claude Test"));

        await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-3), team, resultInR: 2m, first: 1);
        await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-2), team, resultInR: -1m, first: 2);
        await application.GiveContributorsAsync(users: 1, tradesEach: 2, Morning.AddHours(-1), team, resultInR: 1.5m, first: 3);

        var page = await client.PageAsync(Board);
        var read = AgentBrowser.Read(page);
        var screen = ExperienceBrowser.Open(page);

        // It is the experience screen, in the scope of the platform.
        Assert.Contains("<title>Experience</title>", page);
        Assert.Equal("Experience", ExperienceBrowser.Said(Assert.Single(screen.QuerySelectorAll("h1"))));
        Assert.Equal([("Platform", Board, true), ("You", "/experience", false)], ExperienceBrowser.SegmentOf(screen, "x-scope"));
        Assert.Contains("This is how the trades of the agents of all users came out for each AI provider and each model, added up across users.", read);
        Assert.Contains("Every figure is in R: the amount that was risked on a trade", read);

        // The same measures as in the scope of the user, of the 6 trades of all three: 4 won,
        // the total is 5 R, and it ran 2, 4, 3, 2, 3.5, 5, so it fell by 2 R at the most.
        Assert.Equal(["Provider", .. ExperienceBrowser.Measures], ExperienceBrowser.ColumnsOf(page, ByProvider));
        Assert.Equal(
            [["Claude", "6", "66.7 percent", "+0.83 R", "+5 R", "3.5", "2 R", "1 hour", "None"]],
            ExperienceBrowser.RowsOf(page, ByProvider));

        Assert.Equal(["Model", "Provider", .. ExperienceBrowser.Measures], ExperienceBrowser.ColumnsOf(page, ByModel));
        Assert.Equal(
            [["Claude Test", "Claude", "6", "66.7 percent", "+0.83 R", "+5 R", "3.5", "2 R", "1 hour", "None"]],
            ExperienceBrowser.RowsOf(page, ByModel));

        // And the strength of the model across the three, as the Strategist: 6 plans that made
        // 0.83 R on average, of which 6 of 31 leave 0.16.
        Assert.True(ExperienceBrowser.HasTable(page, Strengths));
        Assert.Equal([["Claude Test", "6", "+0.83R average", string.Empty, "+0.16", "6", "67%", "+0.83R"]], ExperienceBrowser.StrengthsOn(screen));
        Assert.Equal([("0", "100", "Strength +0.16 R from 6 samples")], ExperienceBrowser.BarsOn(screen));
        Assert.Equal(
            [["Claude Test", "Claude", "Strategist", "Spot", "1H", "6", "+0.83 R", "+0.16 R"]],
            ExperienceBrowser.RowsOf(page, Slices));

        // It says whose samples these are, what it never shows, and when a row and a record are
        // shown, with the numbers of the file.
        Assert.Contains("Platform-wide sample numbers, with your own agents’ results among them.", read);
        Assert.Contains("A model has a row here only when at least 3 users and 6 samples contribute to it", read);
        Assert.Contains("The board shows no user, no balance, and no single trade.", read);
        Assert.Contains("A provider or a model has a record here only when at least 3 users and 6 closed trades contribute to it", read);

        // And for whom a trade counts, which trades it counts, and what it follows.
        Assert.Contains("A trade counts for the model that held the role of Strategist when its position was opened, and for the provider of that model.", read);
        Assert.Contains("Counted are the trades of all time.", read);
        Assert.Contains("When an agent or an account is deleted, its trades leave the board, and so do the trades of a user who leaves it.", read);
        Assert.Contains("When an agent or an account is deleted, its calls, its trades, and its shadow trades leave the scores, and so do those of a user who leaves the board.", read);

        // A model leads nowhere: the page of a model is of the reader's own trades. The scope
        // leads to those with its segment, and to the catalog.
        Assert.DoesNotContain("/experience/models/", page);
        Assert.Contains(screen.QuerySelectorAll("main a[href='/catalog']"), link => ExperienceBrowser.Said(link) == "Model catalog");
    }

    [Fact]
    public async Task A_record_and_a_strength_that_too_few_contribute_to_are_not_on_the_page_at_all()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var claude = BoardContributors.TeamOf(await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning));
        var gemini = BoardContributors.TeamOf(await application.GiveModelAsync("gemini", Gemini, Morning, displayName: "Gemini Test"));

        // Claude has 6 trades of 3 users. Gemini has 6 trades too, of 2 users.
        await application.GiveContributorsAsync(users: 3, tradesEach: 2, Morning.AddHours(-3), claude);
        await application.GiveContributorsAsync(users: 2, tradesEach: 3, Morning.AddHours(-2), gemini, first: 4);

        var page = await client.PageAsync(Board);

        Assert.Equal(["Claude"], ExperienceBrowser.RowsOf(page, ByProvider).Select(row => row[0]));
        Assert.Equal([StoredAgentRows.TeamModel], ExperienceBrowser.RowsOf(page, ByModel).Select(row => row[0]));
        Assert.Equal([StoredAgentRows.TeamModel], ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(page)).Select(row => row[0]));
        Assert.Equal([StoredAgentRows.TeamModel], ExperienceBrowser.RowsOf(page, Slices).Select(row => row[0]));

        // Nothing says that Gemini has trades here: not its name, not its model, and no number
        // of what is left out. It is the content of the page that says none of it: the foot of
        // every page names the four providers, to say that the service is none of theirs
        // (NFR-LEG-4), and says nothing of anyone's trades.
        var content = DialogMarkup.ContentOf(page);

        Assert.Contains(ByProvider, content);
        Assert.DoesNotContain("Gemini", content, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("not counted", page, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("Not enough data</span>", page);

        // With a choice that leaves too few for anything, the page says so, and has no table.
        var onFutures = await client.PageAsync($"{Board}&market=futures");
        var futures = AgentBrowser.Read(onFutures);

        Assert.Contains("No provider has a record here in Demo: to none of them do at least 3 users and 6 closed trades contribute.", futures);
        Assert.Contains("No model has a record here in Demo: to none of them do at least 3 users and 6 closed trades contribute.", futures);
        Assert.Equal(2, Regex.Count(futures, "No model has a strength here in Demo: to none of them do at least 3 users and 6 samples contribute\\."));
        Assert.DoesNotContain("<table", onFutures);
    }

    [Fact]
    public async Task A_model_whose_calls_enough_contribute_to_and_whose_trades_too_few_has_a_strength_and_no_number_of_trades()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var model = await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning);

        // Three users, each with two calls of the model as the Market Analyst, all right. Only
        // one of them has closed a trade with it.
        var contributors = await application.GiveContributorsAsync(users: 3, tradesEach: 0, Morning.AddHours(-3), BoardContributors.TeamOf(model));

        foreach (var (user, agent) in contributors)
        {
            await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, model, Morning.AddHours(-5), matched: 2);
        }

        await application.GiveTradesAsync(contributors[0].User.Id, contributors[0].AgentId, count: 2, Morning.AddHours(-2), BoardContributors.TeamOf(model));

        var page = await client.PageAsync($"{Board}&role=market-analyst");

        // The six calls are a row: 50 points above a half, of which 6 of 31 leave 9.7. The two
        // trades of one user are no record, so the row says neither them nor how many they are.
        Assert.Equal(
            [[StoredAgentRows.TeamModel, "6", "100.0% hit rate", string.Empty, "+9.7", "Not shown"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(page)));
        Assert.Contains("No provider has a record here in Demo", AgentBrowser.Read(page));
        Assert.DoesNotContain("2 closed trades", AgentBrowser.Read(page));
    }

    [Fact]
    public async Task The_scope_names_no_user_no_agent_and_no_trade()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var team = BoardContributors.TeamOf(await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning));
        var contributors = await application.GiveContributorsAsync(users: 3, tradesEach: 2, Morning.AddHours(-3), team);
        var trades = await application.BoardTrades.OfContributorsAsync(null, Cancellation);

        Assert.Equal(6, trades.Count);

        foreach (var query in new[] { string.Empty, "&mode=demo", "&mode=live", "&role=risk-manager&market=spot&tf=1H&period=7" })
        {
            var page = await client.PageAsync(Board + query);

            // No address of a user and no id of one, of an agent, or of a position: a record is
            // of all of them together.
            Assert.All(contributors, contributor =>
            {
                Assert.DoesNotContain(contributor.User.Email, page, StringComparison.OrdinalIgnoreCase);
                Assert.DoesNotContain(contributor.User.Id.ToString(), page, StringComparison.OrdinalIgnoreCase);
                Assert.DoesNotContain(contributor.AgentId.ToString(), page, StringComparison.OrdinalIgnoreCase);
            });
            Assert.All(trades, trade => Assert.DoesNotContain(trade.Trade.PositionId.ToString(), page, StringComparison.OrdinalIgnoreCase));

            // Neither the name of an agent, nor what it trades, nor an amount of money.
            Assert.DoesNotContain("Seeded", page);
            Assert.DoesNotContain("BTCUSDT", page);
            Assert.DoesNotContain("USDT", page);
        }
    }

    [Fact]
    public async Task The_scope_shows_one_mode_and_leads_to_the_other_with_no_number_of_trades()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var team = BoardContributors.TeamOf(await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning));
        var contributors = await application.GiveContributorsAsync(users: 3, tradesEach: 2, Morning.AddHours(-3), team);

        // Two of the three have a trade in Live as well: too few for a record there.
        foreach (var (user, agent) in contributors.Take(2))
        {
            await application.GiveTradesAsync(user.Id, agent, count: 1, Morning.AddHours(-2), team, mode: TradingMode.Live);
        }

        var page = await client.PageAsync(Board);
        var read = AgentBrowser.Read(page);

        // Told no mode, it shows the one that its user chose last, here Demo, which its segment
        // says, and leads to each mode.
        Assert.Equal(
            [("Demo", $"{Board}&mode=demo", true), ("Live", $"{Board}&mode=live", false)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(page), "x-mode"));
        Assert.Contains("Results in Demo and results in Live are never added up.", read);
        Assert.Equal(["6"], ExperienceBrowser.RowsOf(page, ByProvider).Select(row => row[1]));

        // Asked for Live, it shows Live, which has nothing to show, and does not say that two
        // trades are there: the only numbers of trades on the page are what must contribute,
        // and what a small sample is.
        var live = await client.PageAsync($"{Board}&mode=live");
        var readLive = AgentBrowser.Read(live);

        Assert.Equal(
            [("Demo", $"{Board}&mode=demo", false), ("Live", $"{Board}&mode=live", true)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(live), "x-mode"));
        Assert.Contains("No provider has a record here in Live", readLive);
        Assert.Contains("No model has a strength here in Live", readLive);
        Assert.DoesNotContain("2 closed trades", readLive);
        Assert.DoesNotContain("1 closed trade", readLive);
        Assert.DoesNotContain("<table", live);

        // The choices are in the address, as in the scope of the user, and a link keeps them.
        var address = "/experience?role=risk-manager&scope=platform&mode=demo&market=spot&tf=1H&period=30";
        var chosen = await client.PageAsync(address);

        Assert.Equal("spot", ExperienceBrowser.ChosenIn(chosen, "market"));
        Assert.Equal("1H", ExperienceBrowser.ChosenIn(chosen, "tf"));
        Assert.Equal("30", ExperienceBrowser.ChosenIn(chosen, "period"));
        Assert.Equal(
            [("Demo", address, true), ("Live", "/experience?role=risk-manager&scope=platform&mode=live&market=spot&tf=1H&period=30", false)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(chosen), "x-mode"));
        Assert.Contains("A trade counts for the model that held the role of Risk Manager when its position was opened", AgentBrowser.Read(chosen));
        Assert.Equal(["6"], ExperienceBrowser.RowsOf(chosen, ByProvider).Select(row => row[1]));
    }

    [Fact]
    public async Task A_user_leaves_the_board_and_comes_back_to_it_with_one_press_each()
    {
        using var application = Application();
        using var client = application.CreateClient();

        var team = BoardContributors.TeamOf(await application.GiveModelAsync("claude", StoredAgentRows.TeamModel, Morning));
        var contributors = await application.GiveContributorsAsync(users: 3, tradesEach: 2, Morning.AddHours(-3), team);
        var user = contributors[2].User;

        await client.SignInAsync(user.Email);
        await client.ChoosesAsync(TradingMode.Demo);

        // The third of the three reads the board, which their trades are counted on.
        const string address = "/experience?scope=platform&market=spot";

        var page = await client.PageAsync(address);
        var read = AgentBrowser.Read(page);

        Assert.Equal("Your trades on the board", ExperienceBrowser.Said(ExperienceBrowser.Open(page).QuerySelector("main h2#board-contribution")));
        Assert.Contains("The closed trades of your agents are counted on the board: in records like the ones here, and never under your name.", read);
        Assert.Contains("Leaving the board changes nothing of your own experience records, and you still see the board.", read);
        Assert.Contains("Platform-wide sample numbers, with your own agents’ results among them.", read);
        Assert.Equal(["Leave the board"], ButtonsOn(page));
        Assert.Equal(["6"], ExperienceBrowser.RowsOf(page, ByProvider).Select(row => row[1]));

        // One press leaves it. The page answers with itself, by its own address, so a reload
        // sends no form again.
        using (var left = await client.SendFormAsync(address, LeaveForm, Browser.AntiforgeryTokenIn(page)))
        {
            Assert.Equal(HttpStatusCode.OK, left.StatusCode);
            Assert.Equal(address, left.RequestMessage!.RequestUri!.PathAndQuery);

            page = await left.Content.ReadAsStringAsync(Cancellation);
        }

        read = AgentBrowser.Read(page);

        // Their trades are counted in no record from now on: 4 trades of 2 users are left,
        // which is not shown.
        Assert.False(await application.BoardContribution.OfUserAsync(user.Id, Cancellation));
        Assert.Contains("You have left the board: none of your trades is counted in it.", read);
        Assert.Contains("Platform-wide sample numbers. Your own agents’ results are not among them: you have left the board.", read);
        Assert.Equal(["Count my trades on the board again"], ButtonsOn(page));
        Assert.False(ExperienceBrowser.HasTable(page, ByProvider));
        Assert.False(ExperienceBrowser.HasTable(page, Strengths));
        Assert.Contains("No provider has a record here in Demo", read);

        // Their own records are as they were.
        Assert.Equal(
            ["2"],
            ExperienceBrowser.RowsOf(await client.PageAsync(ExperienceBrowser.Screen), "The track record of each provider in Demo").Select(row => row[1]));

        // The form that left it is no longer on the page: sent again, it is the form of no page.
        using (var again = await client.SendFormAsync(address, LeaveForm, Browser.AntiforgeryTokenIn(page)))
        {
            Assert.Equal(HttpStatusCode.BadRequest, again.StatusCode);
        }

        Assert.False(await application.BoardContribution.OfUserAsync(user.Id, Cancellation));

        // One press comes back, with every trade that they have.
        using (var back = await client.SendFormAsync(address, ReturnForm, Browser.AntiforgeryTokenIn(page)))
        {
            Assert.Equal(HttpStatusCode.OK, back.StatusCode);
            Assert.Equal(address, back.RequestMessage!.RequestUri!.PathAndQuery);

            page = await back.Content.ReadAsStringAsync(Cancellation);
        }

        Assert.True(await application.BoardContribution.OfUserAsync(user.Id, Cancellation));
        Assert.Equal(["Leave the board"], ButtonsOn(page));
        Assert.Equal(["6"], ExperienceBrowser.RowsOf(page, ByProvider).Select(row => row[1]));

        // The scope of the user has no such form: the choice is made where the board is.
        Assert.Empty(ButtonsOn(await client.PageAsync(ExperienceBrowser.Screen)));
    }

    [Fact]
    public async Task A_form_without_the_token_of_its_page_changes_nothing()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // Something that is not the page sends the form, with a token that the page did not give.
        using (var forged = await client.SendFormAsync(Board, LeaveForm, "not-the-token"))
        {
            Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        }

        Assert.True(await application.BoardContribution.OfUserAsync(user.Id, Cancellation));
        Assert.Empty(application.RowsOf(user.Id)["board_opt_outs"]);
    }

    [Fact]
    public async Task The_download_of_a_users_data_says_whether_they_left_the_board()
    {
        var clock = new TestClock(Morning);

        using var application = Application(clock);
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // A user who contributes has made no choice that is stored.
        Assert.Equal(0, JsonDocument.Parse(await client.PageAsync("/account/export")).RootElement.GetProperty("boardOptOuts").GetArrayLength());

        clock.Set(Morning.AddMinutes(10));
        await client.SubmitAsync(Board, LeaveForm);

        // One who left has: when they left, and nothing else.
        var left = Assert.Single(JsonDocument.Parse(await client.PageAsync("/account/export")).RootElement.GetProperty("boardOptOuts").EnumerateArray());

        Assert.Equal(["optedOutAt"], left.EnumerateObject().Select(member => member.Name));
        Assert.Equal(Morning.AddMinutes(10), left.GetProperty("optedOutAt").GetDateTimeOffset());

        // The account page says where the choice is made, and that it is in the download: its
        // link leads to the scope of the platform.
        var account = await client.PageAsync("/account");
        var link = Assert.Single(ExperienceBrowser.Open(account).QuerySelectorAll("main a"), found => ExperienceBrowser.Said(found) == "platform-wide board");

        Assert.Equal(Board, (await client.OpenAsync(link.GetAttribute("href")!)).Address);
        Assert.Contains("Whether you left it is stored with your account, and is in a download.", AgentBrowser.Read(account));
    }

    [Fact]
    public async Task The_segment_of_the_scope_leads_from_each_scope_to_the_other_with_the_same_choices()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        Assert.Equal(
            [("Platform", Board, false), ("You", "/experience", true)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen)), "x-scope"));
        Assert.Equal(
            [("Platform", "/experience?scope=platform&market=futures&period=30", false), ("You", "/experience?market=futures&period=30", true)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(await client.PageAsync($"{ExperienceBrowser.Screen}?market=futures&period=30")), "x-scope"));

        // And the scope of the platform leads back, with the same choices.
        Assert.Equal(
            [("Platform", "/experience?scope=platform&market=futures&period=30", true), ("You", "/experience?market=futures&period=30", false)],
            ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(await client.PageAsync($"{Board}&market=futures&period=30")), "x-scope"));
    }

    [Fact]
    public async Task The_address_that_the_board_had_leads_to_the_scope_for_good_with_the_choices_that_it_made()
    {
        using var application = Application();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The board was a page of its own. A link to it that was kept is answered that it has
        // moved for good, to the scope of the platform.
        foreach (var (was, now) in new[]
                 {
                     (Former, Board),
                     ($"{Former}?mode=live&period=30", $"{Board}&mode=live&period=30"),

                     // The timeframe had another name in its address.
                     ($"{Former}?role=risk-manager&market=spot&timeframe=1H&mode=demo&period=30", $"{Board}&role=risk-manager&mode=demo&market=spot&tf=1H&period=30"),
                 })
        {
            using var answer = await client.GetAsync(was, Cancellation);

            Assert.Equal(HttpStatusCode.MovedPermanently, answer.StatusCode);
            Assert.Equal(now, answer.Headers.Location!.OriginalString);

            // And the scope is there, with those choices.
            using var there = await client.GetAsync(now, Cancellation);

            Assert.Equal(HttpStatusCode.OK, there.StatusCode);
            Assert.Equal(
                ("Platform", true),
                ExperienceBrowser.SegmentOf(ExperienceBrowser.Open(await there.Content.ReadAsStringAsync(Cancellation)), "x-scope").Select(scope => (scope.Says, scope.Shown)).First());
        }

        // An address of it that named what there is not leads to no page.
        using var moved = await client.GetAsync($"{Former}?mode=both", Cancellation);
        using var nowhere = await client.GetAsync(moved.Headers.Location!.OriginalString, Cancellation);

        Assert.Equal(HttpStatusCode.MovedPermanently, moved.StatusCode);
        Assert.Equal(HttpStatusCode.NotFound, nowhere.StatusCode);
    }

    [Theory]
    [InlineData("mode=both")]
    [InlineData("mode=Live")]
    [InlineData("market=1")]
    [InlineData("period=31")]
    [InlineData("role=strategist&role=risk-manager")]
    [InlineData("scope=platform")]
    public async Task An_address_that_names_a_choice_which_there_is_not_is_not_found(string query)
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The last of these names the scope twice.
        using var answer = await client.GetAsync($"{Board}&{query}", Cancellation);

        // Nothing else is shown in its place: neither Demo for a mode that there is not, nor
        // every trade for a period that there is not.
        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
    }

    [Theory]
    [InlineData("/experience/board")]
    [InlineData("/experience/board?mode=live&period=30")]
    [InlineData("/experience?scope=platform")]
    public async Task A_visitor_who_opens_the_board_is_sent_to_sign_in(string page)
    {
        using var application = Application();
        using var client = application.CreateClient();

        // The board is for the users of the service: nothing of it is shown to a visitor.
        var (address, shown) = await client.OpenAsync(page);

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(page)}", address);
        Assert.Contains("<h1>Sign in</h1>", shown);
        Assert.DoesNotContain("Platform-wide", shown);
    }

    /// <summary>The application, with numbers that a test reaches with a few users and trades.</summary>
    private static AccountsApplication Application(TestClock? clock = null) =>
        AgentsApplication.With(
            new StandInMarketData(),
            clock ?? new TestClock(Morning),
            settings: file => file
                .With("Experience:MinSamples", 3)
                .With("Experience:Board:MinUsers", 3)
                .With("Experience:Board:MinTrades", 6));

    /// <summary>
    /// What the buttons of the forms that change something say, in the order of the page: those
    /// of the content of the page. The choices of the screen are forms that ask for a page, and
    /// the frame has forms of its own.
    /// </summary>
    private static IReadOnlyList<string> ButtonsOn(string page) =>
    [
        .. ExperienceBrowser.Open(page)
            .QuerySelectorAll("main form[method='post'] button[type='submit']")
            .Select(ExperienceBrowser.Said),
    ];
}
