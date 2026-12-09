using System.Text.RegularExpressions;
using Ecnanib.Experience;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// The experience screens show a strength score per model, role, market, and timeframe: the
/// role's measure damped toward zero for small samples, measure × n ÷ (n + damping). Slices
/// with fewer samples than the minimum show "not enough data", and the formula is shown in the
/// UI (FR-EXP-3, FR-EXP-4). The experience screen shows the strength of every model in one role
/// as a table of bars as well, with a row for each model, which adds up every market and every
/// timeframe that is left open. See "The screens" in docs/experience.md.
/// </summary>
/// <remarks>
/// The file of these tests takes 3 samples as the minimum, and damps by 25, which is not what the
/// tracked file damps by: so a page that shows 25 shows the damping of its file. The clock
/// stands at the morning of the tests, and everything happened before it.
/// </remarks>
public class StrengthPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Claude = StoredAgentRows.TeamModel;
    private const string Gemini = "gemini-test-model";

    private const string ByModel = "The strength score of each model in each role in Demo";
    private const string OfModel = "The strength score of the model in each role in Demo";

    private const string Formula = "Strength score = measure × n ÷ (n + 25), where n is the sample size.";

    // What stands for the sign of a loss in a figure of the table of strength: the minus of a
    // figure, and not the hyphen of a word.
    private const string Minus = "−";

    private static readonly string[] Columns = ["Role", "Market", "Timeframe", "Samples", "Measure", "Strength score"];

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    [Fact]
    public async Task The_screen_shows_the_strength_of_each_model_in_one_role_as_a_bar_and_a_figure_with_its_formula()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var (agent, claude, gemini) = await TeamAsync(application, user.Id);

        // The model of Gemini made calls as the Market Analyst too, all four of them right.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, gemini, Morning.AddHours(-30), matched: 4);

        var page = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst");
        var screen = ExperienceBrowser.Open(page);

        Assert.Equal("Strength as Market Analyst", ExperienceBrowser.Said(screen.QuerySelector("main h2#x-h")));

        // The formula is beside the heading, with the damping of the configuration file.
        Assert.Equal("strength = measure × n ÷ (n + 25)", ExperienceBrowser.Said(screen.QuerySelector("main #x-h + .mono")));

        // A table with a name, which says the role and the mode, and a heading for every column:
        // the bar and the figure of a strength stand under one.
        Assert.True(ExperienceBrowser.HasTable(page, "The strength of each model as Market Analyst in Demo"));
        Assert.Equal(
            ["Model", "Samples", "Direction hit rate", "Strength", "Trades on its teams", "Win rate", "Average result"],
            ExperienceBrowser.StrengthColumnsOn(screen));

        // The model of Claude was right 3 times of 4: 25 points above a half, of which 4 samples
        // of 29 leave 3.4. The model of Gemini was right 4 times of 4: 50 points, which leave 6.9.
        // The teams with the model of Claude closed four trades, and so did those with the model
        // of Gemini: 2 R, -1 R, 1 R, and nothing, of which two were won.
        Assert.Equal(
            [
                ["Claude Test", "4", "75.0% hit rate", string.Empty, "+3.4", "4", "50%", "+0.50R"],
                [Gemini, "4", "100.0% hit rate", string.Empty, "+6.9", "4", "50%", "+0.50R"],
            ],
            ExperienceBrowser.StrengthsOn(screen));

        // The rows are in the order of the providers and the models, and never of a strength:
        // the screen ranks nothing. The bar says the strength: the one that is furthest from
        // zero fills its side, and the other stands to it as its strength does. It says the same
        // in words, to a pointer that rests on it and to a screen reader.
        Assert.Equal(
            [
                ("0", "50", "Strength +3.4 percentage points from 4 samples"),
                ("0", "100", "Strength +6.9 percentage points from 4 samples"),
            ],
            ExperienceBrowser.BarsOn(screen));
        Assert.All(
            screen.QuerySelectorAll("main .xbar"),
            bar => Assert.Equal(("img", bar.GetAttribute("aria-label")), (bar.GetAttribute("role"), bar.GetAttribute("title"))));

        // Each row names its model with its mark, and is named by it for a screen reader.
        Assert.Equal(
            [("claude", "Claude Test"), ("gemini", Gemini)],
            screen.QuerySelectorAll("main [aria-labelledby='x-h'] tbody th[scope='row'] .pc")
                .Select(mark => (mark.GetAttribute("data-p")!, mark.GetAttribute("aria-label")!)));

        // Under the table: whose samples these are, what a row adds up, the unit of a strength,
        // and what the last three columns count.
        var read = AgentBrowser.Read(page);

        Assert.Contains("Only your own agents’ results. Rows show “Not enough data” until 3 samples build up.", read);
        Assert.Contains("Each row adds up every market and every timeframe, and every sample, however old.", read);
        Assert.Contains("The strength of an analyst is in percentage points: how far its hit rate is above or below 50%, damped.", read);
        Assert.Contains("The last three columns are of the closed trades of every team that the model was on, in any role, of all time", read);

        // The Strategist is measured by its plans, in R: four that made 0.5 R on average, of
        // which 4 of 29 leave 0.07. And the Risk Manager by what it approved less what it
        // vetoed: 0.5 R less -1 R, of which 6 samples of 31 leave 0.29.
        var ofStrategist = ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen));

        Assert.Equal("Average result of plans", ExperienceBrowser.StrengthColumnsOn(ofStrategist)[2]);
        Assert.Equal([[Gemini, "4", "+0.50R average", string.Empty, "+0.07", "4", "50%", "+0.50R"]], ExperienceBrowser.StrengthsOn(ofStrategist));
        Assert.Equal([("0", "100", "Strength +0.07 R from 4 samples")], ExperienceBrowser.BarsOn(ofStrategist));
        Assert.Contains("The strength is in R, as its measure is.", ExperienceBrowser.Said(ofStrategist.QuerySelector("main")));

        var ofRiskManager = ExperienceBrowser.Open(await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager"));

        Assert.Equal("Value of its vetoes", ExperienceBrowser.StrengthColumnsOn(ofRiskManager)[2]);
        Assert.Equal(
            [["Claude Test", "6 (4 approved, 2 vetoed)", "+1.50R veto value", string.Empty, "+0.29", "4", "50%", "+0.50R"]],
            ExperienceBrowser.StrengthsOn(ofRiskManager));

        // A model leads to its page, in the mode of the screen.
        Assert.Equal(
            $"{ExperienceBrowser.ModelPage(claude)}?mode=demo",
            ofRiskManager.QuerySelector("main [aria-labelledby='x-h'] tbody th a")!.GetAttribute("href"));
    }

    [Fact]
    public async Task A_row_adds_up_every_market_and_timeframe_that_is_left_open_from_the_samples_themselves_and_says_so()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var (_, claude, _) = await TeamAsync(application, user.Id);
        var futures = await application.GiveAgentAsync(
            user.Id, Morning.AddDays(-2), name: "Futures", market: Market.Futures, timeframe: Timeframe.FourHours);

        // The same model was right 3 times of 4 on Spot on the hour, and wrong 4 times of 4 on
        // Futures on 4 hours.
        await application.GiveCallsAsync(user.Id, futures, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 4);

        async Task<(string[] Row, (string Loss, string Gain, string Says) Bar, string Read)> ShownAsync(string choices)
        {
            var page = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst{choices}");
            var screen = ExperienceBrowser.Open(page);

            return (Assert.Single(ExperienceBrowser.StrengthsOn(screen)), Assert.Single(ExperienceBrowser.BarsOn(screen)), AgentBrowser.Read(page));
        }

        // With nothing chosen, a row is of all eight calls: right 3 times of 8, which is 12.5
        // points below a half, and not the mean of +25 and -50. 8 samples of 33 leave 3 of them.
        var all = await ShownAsync(string.Empty);

        Assert.Equal(["Claude Test", "8", "37.5% hit rate", string.Empty, $"{Minus}3.0", "4", "50%", "+0.50R"], all.Row);
        Assert.Equal(("100", "0", "Strength -3 percentage points from 8 samples"), all.Bar);

        // It says that such a row goes beyond a strength score, and that nothing is recommended from it.
        Assert.Contains(
            "Each row adds up every market and every timeframe, and every sample, however old. A strength score is of one market and one "
            + "timeframe, so such a row goes beyond one: nothing is recommended from it, and the scores themselves are under “By market and timeframe” below.",
            all.Read);

        // With a market chosen, a row is of that market over every timeframe, and with a
        // timeframe chosen the other way: here each leaves one slice.
        var onFutures = await ShownAsync("&market=futures");

        Assert.Equal(["Claude Test", "4", "0.0% hit rate", string.Empty, $"{Minus}6.9"], onFutures.Row[..5]);
        Assert.Contains("Each row adds up every timeframe on Futures, and every sample, however old.", onFutures.Read);

        var onTheHour = await ShownAsync("&tf=1H");

        Assert.Equal(["Claude Test", "4", "75.0% hit rate", string.Empty, "+3.4"], onTheHour.Row[..5]);
        Assert.Contains("Each row adds up every market on 1H, and every sample, however old.", onTheHour.Read);

        // With both chosen, a row is the slice: the same sample, the same measure, and the same
        // score as the table of the strength scores has for it, and the screen says that it is one.
        var slice = await ShownAsync("&market=spot&tf=1H");

        Assert.Equal(["Claude Test", "4", "75.0% hit rate", string.Empty, "+3.4", "4", "50%", "+0.50R"], slice.Row);
        Assert.Equal(("0", "100", "Strength +3.4 percentage points from 4 samples"), slice.Bar);
        Assert.Contains("Each row is the strength score of its model on Spot on 1H, from every sample, however old.", slice.Read);
        Assert.DoesNotContain("goes beyond one", slice.Read);

        // The trades of the teams of a model are of the market and the timeframe of the screen
        // too: no team of the model closed a trade on Futures.
        Assert.Equal(["0", "n/a", "n/a"], onFutures.Row[5..]);

        // A period is of the track records under the table, and of the strength scores: a row
        // of the table counts every sample, however old.
        Assert.Equal(all.Row, (await ShownAsync("&period=7")).Row);
    }

    [Fact]
    public async Task The_screen_shows_the_strength_score_of_each_model_on_each_market_and_timeframe_with_its_formula()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var (_, claude, gemini) = await TeamAsync(application, user.Id);

        var page = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst");
        var read = AgentBrowser.Read(page);

        Assert.Contains("<h2 id=\"experience-strengths\">By market and timeframe</h2>", page);

        // The formula is shown, with the damping of the configuration file, and from how many
        // samples on a slice has a score.
        Assert.Contains(Formula, read);
        Assert.Contains("A slice of fewer than 3 samples says \"Not enough data\", and has no score.", read);

        // And how each role is measured, and that a vetoed plan is followed without an order.
        Assert.Contains("the share of the calls that were not neutral whose direction matched the price change over the next 4 closed candles, minus 50 percent", read);
        Assert.Contains("Strategist: the average R of the plans that were executed.", read);
        Assert.Contains("Risk Manager: the average R of the plans that it approved, minus the average R that the plans which it vetoed would have produced.", read);
        Assert.Contains("with the stop-loss taken to be hit first when both fall inside one candle. A shadow trade never places an order.", read);

        // The Market Analyst was right 3 times of 4, which is 25 points above a half, and 4
        // samples of 29 leave 3.4 of them.
        Assert.Equal(["Model", "Provider", .. Columns], ExperienceBrowser.ColumnsOf(page, ByModel));
        Assert.Equal(
            [["Claude Test", "Claude", "Market Analyst", "Spot", "1H", "4", "+25 percentage points", "+3.4 percentage points"]],
            ExperienceBrowser.RowsOf(page, ByModel));

        // The Risk Manager approved plans that made 0.5 R on average and vetoed plans that would
        // have lost 1 R: 1.5 R, of which 6 samples of 31 leave 0.29. The Strategist made 0.5 R
        // on average, of which 4 of 29 leave 0.07.
        Assert.Equal(
            [["Claude Test", "Claude", "Risk Manager", "Spot", "1H", "6 (4 approved, 2 vetoed)", "+1.5 R", "+0.29 R"]],
            ExperienceBrowser.RowsOf(await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager"), ByModel));
        Assert.Equal(
            [[Gemini, "Gemini", "Strategist", "Spot", "1H", "4", "+0.5 R", "+0.07 R"]],
            ExperienceBrowser.RowsOf(await client.PageAsync(ExperienceBrowser.Screen), ByModel));

        // The scores are of the mode that the screen shows, which the section says in words:
        // the screen has no badge, which is of an agent.
        Assert.Contains("A strength score says how well a model did one role, on one market and one timeframe, in Demo.", read);
        Assert.DoesNotContain(AgentBrowser.Badge(TradingMode.Demo), page);

        // Each model leads to its page, in the mode of the screen, and it says what the scores follow.
        Assert.Contains($"<a href=\"{ExperienceBrowser.ModelPage(claude)}?mode=demo\">Claude Test</a>", page);
        Assert.Contains($"<a href=\"{ExperienceBrowser.ModelPage(gemini)}?mode=demo\">{Gemini}</a>", await client.PageAsync(ExperienceBrowser.Screen));
        Assert.Contains("When you delete an agent, they are deleted with it, and its calls, its trades, and its shadow trades leave the scores.", read);

        // Nothing is left out, so nothing is noted.
        Assert.DoesNotContain("role=\"note\"", page);
    }

    [Fact]
    public async Task A_slice_below_the_minimum_sample_says_not_enough_data_and_no_score()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var claude = await application.GiveModelAsync("claude", Claude, Morning);

        // Two calls, both right, where three are the minimum sample: the best measure there is,
        // and nothing to go by.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 2);

        const string ofAnalyst = $"{ExperienceBrowser.Screen}?role=market-analyst";

        var page = await client.PageAsync(ofAnalyst);
        var screen = ExperienceBrowser.Open(page);

        // It says its sample, and neither a measure nor a score: in the table of the strength
        // scores, and in the table of strength, which has no bar and no figure for it. No team
        // of the model has closed a trade.
        Assert.Equal([[Claude, "Claude", "Market Analyst", "Spot", "1H", "2", "Not enough data"]], ExperienceBrowser.RowsOf(page, ByModel));
        Assert.Equal([[Claude, "2", "Not enough data", "0", "n/a", "n/a"]], ExperienceBrowser.StrengthsOn(screen));
        Assert.Empty(ExperienceBrowser.BarsOn(screen));
        Assert.DoesNotContain("percentage points</td>", page);
        Assert.DoesNotContain("% hit rate", page);

        // One more call is the minimum sample, and the slice has its measure and its score.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddDays(-1), matched: 1);

        page = await client.PageAsync(ofAnalyst);
        screen = ExperienceBrowser.Open(page);

        Assert.Equal(
            [[Claude, "Claude", "Market Analyst", "Spot", "1H", "3", "+50 percentage points", "+5.4 percentage points"]],
            ExperienceBrowser.RowsOf(page, ByModel));
        Assert.Equal([[Claude, "3", "100.0% hit rate", string.Empty, "+5.4", "0", "n/a", "n/a"]], ExperienceBrowser.StrengthsOn(screen));
        Assert.Equal([("0", "100", "Strength +5.4 percentage points from 3 samples")], ExperienceBrowser.BarsOn(screen));
    }

    [Fact]
    public async Task A_measure_that_cannot_be_said_is_written_as_not_available()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var claude = await application.GiveModelAsync("claude", Claude, Morning);

        // The Risk Manager approved three plans, and vetoed none that has a result: it has the
        // minimum sample, and nothing to take away from what it approved.
        foreach (var hour in Enumerable.Range(0, 3))
        {
            await application.GiveTradeAsync(user.Id, agent, Morning.AddHours(-20 + hour), resultInR: 1m, roles: [(Role.RiskManager, claude)]);
        }

        var page = await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager");
        var screen = ExperienceBrowser.Open(page);

        Assert.Equal(
            [[Claude, "Claude", "Risk Manager", "Spot", "1H", "3 (3 approved, 0 vetoed)", "Not available", "Not available"]],
            ExperienceBrowser.RowsOf(page, ByModel));

        // The table of strength says the same, with no bar: there is no strength to draw.
        Assert.Equal(
            [[Claude, "3 (3 approved, 0 vetoed)", "Not available", "Not available", "3", "100%", "+1.00R"]],
            ExperienceBrowser.StrengthsOn(screen));
        Assert.Empty(ExperienceBrowser.BarsOn(screen));
    }

    [Fact]
    public async Task A_screen_with_nothing_measured_says_so_and_shows_the_formula_all_the_same()
    {
        using var application = Application();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        foreach (var path in new[] { ExperienceBrowser.Screen, $"{ExperienceBrowser.Screen}?mode=live&market=futures" })
        {
            var page = await client.PageAsync(path);
            var read = AgentBrowser.Read(page);
            var mode = path.Contains("live", StringComparison.Ordinal) ? "Live" : "Demo";

            // In place of the table of strength, and in place of the table of the strength scores.
            Assert.Equal(
                2,
                Regex.Count(read, $"Nothing is measured here in {mode} yet: no call of an analyst is scored, no plan is executed, and no vetoed plan has a result\\."));
            Assert.Contains(Formula, read);
            Assert.Contains("strength = measure × n ÷ (n + 25)", read);
            Assert.DoesNotContain("<table", page);
        }
    }

    [Fact]
    public async Task The_strength_scores_follow_the_filter_and_the_mode_of_the_page()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var (agent, claude, _) = await TeamAsync(application, user.Id);
        var futures = await application.GiveAgentAsync(
            user.Id, Morning.AddDays(-2), name: "Futures", market: Market.Futures, timeframe: Timeframe.FourHours);

        // The same model was wrong on Futures on 4 hours, in Demo, and wrong in Live.
        await application.GiveCallsAsync(user.Id, futures, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 4);
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), missed: 3, mode: TradingMode.Live);

        async Task<IReadOnlyList<string>> SlicesOf(string query, string caption = ByModel) =>
            [.. ExperienceBrowser.RowsOf(await client.PageAsync(ExperienceBrowser.Screen + query), caption).Select(row => string.Join(" | ", row[2..6]))];

        // The screen is of one role, and of the Strategist when it is told none. Each market
        // and timeframe of the role is a slice of its own.
        Assert.Equal(["Strategist | Spot | 1H | 4"], await SlicesOf(string.Empty));
        Assert.Equal(["Strategist | Spot | 1H | 4"], await SlicesOf("?role=strategist"));
        Assert.Equal(["Risk Manager | Spot | 1H | 6 (4 approved, 2 vetoed)"], await SlicesOf("?role=risk-manager"));
        Assert.Equal(
            ["Market Analyst | Spot | 1H | 4", "Market Analyst | Futures | 4H | 4"],
            await SlicesOf("?role=market-analyst"));

        // A market and a timeframe each leave the other slices out.
        Assert.Equal(["Market Analyst | Futures | 4H | 4"], await SlicesOf("?role=market-analyst&market=futures"));
        Assert.Equal(["Market Analyst | Futures | 4H | 4"], await SlicesOf("?role=market-analyst&tf=4H"));
        Assert.Equal(["Market Analyst | Spot | 1H | 4"], await SlicesOf("?role=market-analyst&market=spot&tf=1H"));

        // A period counts a call by the close of its candle: these were all made in the last 7 days.
        Assert.Equal(2, (await SlicesOf("?role=market-analyst&period=7")).Count);

        // In Live there is what happened in Live, and nothing of Demo: the table says its mode.
        var live = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst&mode=live");

        Assert.False(ExperienceBrowser.HasTable(live, ByModel));
        Assert.Equal(
            [["Claude Test", "Claude", "Market Analyst", "Spot", "1H", "3", "-50 percentage points", "-5.4 percentage points"]],
            ExperienceBrowser.RowsOf(live, "The strength score of each model in each role in Live"));
        Assert.Contains("in Live.", AgentBrowser.Read(live));

        // And so does the table of strength: wrong 3 times of 3 in Live, of which 3 samples of
        // 28 leave 5.4 points. No team of the model closed a trade in Live.
        var ofLive = ExperienceBrowser.Open(live);

        Assert.True(ExperienceBrowser.HasTable(live, "The strength of each model as Market Analyst in Live"));
        Assert.Equal([["Claude Test", "3", "0.0% hit rate", string.Empty, $"{Minus}5.4", "0", "n/a", "n/a"]], ExperienceBrowser.StrengthsOn(ofLive));
        Assert.Equal([("100", "0", "Strength -5.4 percentage points from 3 samples")], ExperienceBrowser.BarsOn(ofLive));
    }

    [Fact]
    public async Task The_page_of_a_model_shows_its_strength_in_each_role_and_of_no_other_model()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var (_, claude, gemini) = await TeamAsync(application, user.Id);

        var page = await client.PageAsync(ExperienceBrowser.ModelPage(claude));
        var read = AgentBrowser.Read(page);

        Assert.Contains("<h2 id=\"model-experience-strengths\">Strength by role</h2>", page);
        Assert.Contains(Formula, read);

        // The slices of the model alone, by role: a row does not name the model again.
        Assert.Equal(Columns, ExperienceBrowser.ColumnsOf(page, OfModel));
        Assert.Equal(
            [
                ["Market Analyst", "Spot", "1H", "4", "+25 percentage points", "+3.4 percentage points"],
                ["Risk Manager", "Spot", "1H", "6 (4 approved, 2 vetoed)", "+1.5 R", "+0.29 R"],
            ],
            ExperienceBrowser.RowsOf(page, OfModel));

        Assert.Equal(
            [["Strategist", "Spot", "1H", "4", "+0.5 R", "+0.07 R"]],
            ExperienceBrowser.RowsOf(await client.PageAsync(ExperienceBrowser.ModelPage(gemini)), OfModel));

        // A model that nothing of the user counts for says that, and shows the formula all the same.
        var unused = await application.GiveModelAsync("grok", "grok-test-model", Morning);
        var none = await client.PageAsync(ExperienceBrowser.ModelPage(unused));

        Assert.Contains("Nothing is measured here in Demo yet", AgentBrowser.Read(none));
        Assert.Contains(Formula, AgentBrowser.Read(none));
        Assert.DoesNotContain("<table", none);
    }

    [Fact]
    public async Task What_the_scores_leave_out_is_said()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2));
        var claude = await application.GiveModelAsync("claude", Claude, Morning);

        // One call waits for its candles, and two could not be scored. Two vetoed plans are
        // followed still, and one was never entered.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, claude, Morning.AddHours(-1), matched: 3, awaiting: 1, withoutCandles: 2);
        await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-3), open: true);
        await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-2), open: true);
        await application.GiveShadowTradeAsync(user.Id, agent, claude, Morning.AddHours(-4), resultInR: null, outcome: ShadowOutcome.NotEntered);

        static IEnumerable<string> NotesOn(string page) =>
            Regex.Matches(page, "<p [^>]*role=\"note\"[^>]*>(.*?)</p>").Select(note => AgentBrowser.Read(note.Groups[1].Value));

        // The screen is of one role, and says what is left out of the scores of that role: the
        // calls where it is of an analyst.
        var ofAnalyst = await client.PageAsync($"{ExperienceBrowser.Screen}?role=market-analyst");

        Assert.Equal(
            [
                "1 call of an analyst is not counted yet: it is scored once 4 candles have closed after it.",
                "2 calls of analysts are not counted: the candles after them could no longer be had from Binance.",
            ],
            NotesOn(ofAnalyst));

        // Only what has an outcome is a sample.
        Assert.Equal(
            [[Claude, "Claude", "Market Analyst", "Spot", "1H", "3", "+50 percentage points", "+5.4 percentage points"]],
            ExperienceBrowser.RowsOf(ofAnalyst, ByModel));

        // And the vetoed plans where it is of the Risk Manager.
        Assert.Equal(
            [
                "2 vetoed plans are not counted yet: their shadow trades have reached neither their stop-loss nor their take-profit.",
                "1 vetoed plan is not counted, because its shadow trade has no result: its entry was not reached, its stop-loss or take-profit "
                    + "was on the wrong side of its entry, or the candles after it could no longer be had from Binance.",
            ],
            NotesOn(await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager")));

        // The Strategist is measured by neither, and nothing is left out of its scores.
        Assert.Empty(NotesOn(await client.PageAsync(ExperienceBrowser.Screen)));
    }

    [Fact]
    public async Task A_user_sees_nothing_of_the_strength_scores_of_another_user()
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

        // Both use the same model, whose page has one address for everyone.
        var model = await application.GiveModelAsync("claude", Claude, Morning);
        await application.GiveCallsAsync(
            ada.Id, await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2)), Role.MarketAnalyst, model, Morning.AddHours(-5), matched: 4);
        await application.GiveCallsAsync(
            grace.Id, await application.GiveAgentAsync(grace.Id, Morning.AddDays(-2)), Role.MarketAnalyst, model, Morning.AddHours(-5), missed: 8);

        string[] adas = ["Market Analyst", "Spot", "1H", "4", "+50 percentage points", "+6.9 percentage points"];
        string[] graces = ["Market Analyst", "Spot", "1H", "8", "-50 percentage points", "-12.1 percentage points"];

        const string ofAnalyst = $"{ExperienceBrowser.Screen}?role=market-analyst";

        var adasScreen = await adasBrowser.PageAsync(ofAnalyst);
        var gracesScreen = await gracesBrowser.PageAsync(ofAnalyst);

        Assert.Equal([adas], ExperienceBrowser.RowsOf(await adasBrowser.PageAsync(ExperienceBrowser.ModelPage(model)), OfModel));
        Assert.Equal([graces], ExperienceBrowser.RowsOf(await gracesBrowser.PageAsync(ExperienceBrowser.ModelPage(model)), OfModel));
        Assert.Equal([[Claude, "Claude", .. adas]], ExperienceBrowser.RowsOf(adasScreen, ByModel));
        Assert.Equal([[Claude, "Claude", .. graces]], ExperienceBrowser.RowsOf(gracesScreen, ByModel));

        // The table of strength is of each user's own calls as well.
        Assert.Equal(
            [[Claude, "4", "100.0% hit rate", string.Empty, "+6.9", "0", "n/a", "n/a"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(adasScreen)));
        Assert.Equal(
            [[Claude, "8", "0.0% hit rate", string.Empty, $"{Minus}12.1", "0", "n/a", "n/a"]],
            ExperienceBrowser.StrengthsOn(ExperienceBrowser.Open(gracesScreen)));
    }

    /// <summary>
    /// Gives a user an agent whose team did something in every role, in Demo, on Spot on the
    /// hour: a model of Claude was the Market Analyst, right 3 times of 4, and the Risk Manager,
    /// which approved four plans and vetoed two. A model of Gemini was the Strategist of the four.
    /// </summary>
    private static async Task<(Guid Agent, Guid Claude, Guid Gemini)> TeamAsync(AccountsApplication application, Guid userId)
    {
        // The model of Claude has a name that its provider gives it, and the one of Gemini has
        // none. It is in the catalog before the agent is given its team, which would put it
        // there without one.
        var claude = await application.GiveModelAsync("claude", Claude, Morning, displayName: "Claude Test");
        var gemini = await application.GiveModelAsync("gemini", Gemini, Morning);
        var agent = await application.GiveAgentAsync(userId, Morning.AddDays(-2));

        await application.GiveCallsAsync(userId, agent, Role.MarketAnalyst, claude, Morning.AddHours(-5), matched: 3, missed: 1);

        // Four plans were executed: 2 R, -1 R, 1 R, and nothing, which is 0.5 R on average.
        foreach (var (result, hour) in new[] { 2m, -1m, 1m, 0m }.Select((result, hour) => (result, hour)))
        {
            await application.GiveTradeAsync(
                userId, agent, Morning.AddHours(-20 + hour), resultInR: result, roles: [(Role.Strategist, gemini), (Role.RiskManager, claude)]);
        }

        // And two were vetoed, which would have lost 1 R on average.
        await application.GiveShadowTradeAsync(userId, agent, claude, Morning.AddHours(-9), resultInR: -1.2m);
        await application.GiveShadowTradeAsync(userId, agent, claude, Morning.AddHours(-8), resultInR: -0.8m);

        return (agent, claude, gemini);
    }

    /// <summary>The application, with a minimum sample that a test reaches with a few rows.</summary>
    private static AccountsApplication Application() =>
        AgentsApplication.With(new StandInMarketData(), new TestClock(Morning), settings: file => file.With("Experience:MinSamples", 3));
}
