using Ecnanib.Agents;
using Ecnanib.Catalog;
using Ecnanib.Experience;
using Ecnanib.Shared;
using Ecnanib.WebUi.Pages.Experience;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.Primitives;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// How the experience screens write a track record and a strength, how they name what they show
/// in an address and read it from one (FR-EXP-2, FR-EXP-4), and how the form of the recommended
/// team carries the team that its page showed (FR-TEAM-4). See "The screens" in docs/experience.md.
/// </summary>
public class ExperienceTextTests
{
    [Theory]
    [InlineData("1.254", "+1.25 R")]
    [InlineData("1.255", "+1.26 R")]
    [InlineData("2", "+2 R")]
    [InlineData("0.5", "+0.5 R")]
    [InlineData("-0.5", "-0.5 R")]
    [InlineData("-1.119", "-1.12 R")]
    [InlineData("0", "0 R")]

    // What rounds to nothing is written as nothing, without a sign.
    [InlineData("0.004", "0 R")]
    [InlineData("-0.004", "0 R")]
    public void A_result_in_R_says_its_sign_and_two_decimal_places_at_the_most(string result, string written)
    {
        Assert.Equal(written, ExperiencePages.InR(decimal.Parse(result, System.Globalization.CultureInfo.InvariantCulture)));
    }

    [Fact]
    public void A_measure_that_a_record_cannot_say_is_written_as_not_available()
    {
        Assert.Equal("Not available", ExperiencePages.InR(null));
        Assert.Equal("Not available", ExperiencePages.Held(null));

        var none = TrackRecord.Of([], minSamples: 1);

        Assert.Equal("Not available", ExperiencePages.WinRate(none));
        Assert.Equal("Not available", ExperiencePages.ProfitFactor(none));

        // A record with no losing trade has nothing to divide by, and says that.
        Assert.Equal("No losing trade", ExperiencePages.ProfitFactor(TrackRecord.Of([Trades.Closed(1, 1m)], minSamples: 1)));

        // Sums that are out of the range of a number are not said, and are not "no losing trade".
        var beyond = TrackRecord.Of([Trades.Closed(1, decimal.MaxValue), Trades.Closed(2, decimal.MaxValue)], minSamples: 1);

        Assert.Equal("Not available", ExperiencePages.ProfitFactor(beyond));
        Assert.Equal("Not available", ExperiencePages.Drawdown(beyond));
        Assert.Equal("Not available", ExperiencePages.InR(beyond.TotalR));
    }

    [Theory]
    [InlineData(0, "0 seconds")]
    [InlineData(1, "1 second")]
    [InlineData(59, "59 seconds")]
    [InlineData(60, "1 minute")]
    [InlineData(2700, "45 minutes")]
    [InlineData(3600, "1 hour")]
    [InlineData(4200, "1 hour 10 minutes")]
    [InlineData(7260, "2 hours 1 minute")]
    [InlineData(86_400, "1 day")]
    [InlineData(90_000, "1 day 1 hour")]

    // The two largest units: minutes are not said beside days.
    [InlineData(88_200, "1 day")]
    [InlineData(266_400, "3 days 2 hours")]
    public void A_holding_time_is_written_in_its_two_largest_units(int seconds, string written)
    {
        Assert.Equal(written, ExperiencePages.Held(TimeSpan.FromSeconds(seconds)));
    }

    [Fact]
    public void The_filter_of_the_page_of_a_model_is_named_in_an_address_as_it_is_read_from_one()
    {
        var model = Guid.CreateVersion7();

        // A filter that chooses nothing adds nothing to an address.
        Assert.Equal($"/experience/models/{model}", ExperiencePages.ModelPath(model, TrackRecordFilter.None));
        Assert.Equal(TrackRecordFilter.None, ExperiencePages.FilterOf(new QueryCollection()));

        // Every filter that can be chosen is read back from the address that names it. The page
        // of a model says every role, so its address names none.
        foreach (var role in (Role?[])[null, .. Enum.GetValues<Role>()])
        {
            foreach (var market in (Market?[])[null, .. Enum.GetValues<Market>()])
            {
                foreach (var timeframe in (Timeframe?[])[null, .. Timeframes.All])
                {
                    foreach (var mode in (TradingMode?[])[null, .. Enum.GetValues<TradingMode>()])
                    {
                        foreach (var period in TrackPeriods.All)
                        {
                            var filter = new TrackRecordFilter(role, market, timeframe, mode, period);

                            Assert.Equal(
                                filter with { Role = null },
                                ExperiencePages.FilterOf(QueryOf(ExperiencePages.ModelPath(model, filter))));
                        }
                    }
                }
            }
        }

        Assert.Equal(
            $"/experience/models/{model}?market=futures&tf=15m&mode=live&period=365",
            ExperiencePages.ModelPath(
                model, new TrackRecordFilter(Role.RiskManager, Market.Futures, Timeframe.FifteenMinutes, TradingMode.Live, TrackPeriod.Last365Days)));
    }

    [Fact]
    public void The_address_of_the_experience_screen_says_only_what_is_not_the_usual_and_is_read_back_as_it_was_written()
    {
        // With nothing said, the screen shows the Strategist, by the user's own samples, on
        // every market and timeframe, of all time, with no agent chosen. Its mode is the one
        // that the user of the device last chose, which is Live on a device that has chosen none.
        Assert.Equal(
            new ExperienceView(Role.Strategist, StrengthScope.Own, TradingMode.Live, Market: null, Timeframe: null, TrackPeriod.AllTime, Agent: null),
            ExperienceView.Usual);
        Assert.False(ExperienceView.Usual.SaysMode);
        Assert.Equal("/experience", ExperiencePages.PathOf(ExperienceView.Usual));

        foreach (var chosenLast in Enum.GetValues<TradingMode>())
        {
            Assert.Equal(ExperienceView.Usual with { Mode = chosenLast }, ExperiencePages.Of(new QueryCollection(), chosenLast));
            Assert.Equal("/experience", ExperiencePages.PathOf(ExperienceView.Usual with { Mode = chosenLast }));
        }

        var agent = Guid.CreateVersion7();

        // Every view that can be chosen is read back from the address that names it.
        foreach (var role in Enum.GetValues<Role>())
        {
            foreach (var scope in Enum.GetValues<StrengthScope>())
            {
                foreach (var mode in Enum.GetValues<TradingMode>())
                {
                    foreach (var market in (Market?[])[null, .. Enum.GetValues<Market>()])
                    {
                        foreach (var timeframe in (Timeframe?[])[null, .. Timeframes.All])
                        {
                            foreach (var period in TrackPeriods.All)
                            {
                                foreach (var chosen in (Guid?[])[null, agent])
                                {
                                    // A view that says its mode is read back in it, whatever
                                    // was chosen last on the device. One that says none is of
                                    // the mode that was chosen last, and says none again.
                                    var view = new ExperienceView(role, scope, mode, market, timeframe, period, chosen);
                                    var said = view.In(mode);

                                    Assert.Equal(said, ExperiencePages.Of(QueryOf(ExperiencePages.PathOf(said)), ExperiencePages.OtherThan(mode)));
                                    Assert.Equal(view, ExperiencePages.Of(QueryOf(ExperiencePages.PathOf(view)), mode));
                                    Assert.DoesNotContain("mode=", ExperiencePages.PathOf(view), StringComparison.Ordinal);
                                }
                            }
                        }
                    }
                }
            }
        }

        // In the order of role, scope, mode, market, timeframe, agent, and period.
        Assert.Equal(
            $"/experience?role=risk-manager&scope=platform&mode=live&market=futures&tf=15m&agent={agent}&period=365",
            ExperiencePages.PathOf(new ExperienceView(
                Role.RiskManager, StrengthScope.Platform, TradingMode.Live, Market.Futures, Timeframe.FifteenMinutes, TrackPeriod.Last365Days, agent)
            {
                SaysMode = true,
            }));

        // The mode is said whichever it is, by a view that says its mode: what a choice of the mode leads to.
        Assert.Equal("/experience?mode=demo", ExperiencePages.PathOf(ExperienceView.Usual.In(TradingMode.Demo)));
        Assert.Equal("/experience?mode=live", ExperiencePages.PathOf(ExperienceView.Usual.In(TradingMode.Live)));

        // What a form of the screen carries along beside its own choices: the others that are made.
        Assert.Equal(
            new[] { KeyValuePair.Create("scope", "platform"), KeyValuePair.Create("agent", agent.ToString()) },
            ExperiencePages.ChoicesOf(
                ExperienceView.Usual with { Scope = StrengthScope.Platform, Market = Market.Spot, Timeframe = Timeframe.OneHour, Agent = agent },
                "market",
                "tf"));
        Assert.Equal(
            new[] { KeyValuePair.Create("scope", "platform"), KeyValuePair.Create("mode", "demo"), KeyValuePair.Create("agent", agent.ToString()) },
            ExperiencePages.ChoicesOf(
                ExperienceView.Usual.In(TradingMode.Demo) with { Scope = StrengthScope.Platform, Market = Market.Spot, Timeframe = Timeframe.OneHour, Agent = agent },
                "market",
                "tf"));

        // A link from another page names a filter: the user's own scores, by its choices. One
        // that names no role leads to the Strategist, and one that names no mode says none.
        Assert.Equal("/experience", ExperiencePages.Path(TrackRecordFilter.None));
        Assert.Equal(
            "/experience?market=spot&tf=1H",
            ExperiencePages.Path(TrackRecordFilter.None with { Market = Market.Spot, Timeframe = Timeframe.OneHour }));
        Assert.Equal(
            "/experience?role=risk-manager&mode=live&market=futures&tf=15m&period=365",
            ExperiencePages.Path(new TrackRecordFilter(Role.RiskManager, Market.Futures, Timeframe.FifteenMinutes, TradingMode.Live, TrackPeriod.Last365Days)));
        Assert.Equal(
            "/experience?mode=demo",
            ExperiencePages.Path(new TrackRecordFilter(Role.Strategist, null, null, TradingMode.Demo, TrackPeriod.AllTime)));
    }

    [Theory]
    [InlineData("role=Strategist")]
    [InlineData("role=any")]
    [InlineData("scope=own")]
    [InlineData("scope=Platform")]
    [InlineData("mode=both")]
    [InlineData("mode=Live")]
    [InlineData("market=1")]
    [InlineData("tf=1h")]
    [InlineData("tf=OneHour")]
    [InlineData("period=31")]
    [InlineData("period=all")]
    [InlineData("agent=1")]
    [InlineData("agent=0193a1b2c3d47e5f8a9b0c1d2e3f4a5b")]
    [InlineData("agent=0193A1B2-C3D4-7E5F-8A9B-0C1D2E3F4A5B")]
    [InlineData("agent={0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b}")]
    [InlineData("scope=you&scope=platform")]
    [InlineData("mode=demo&mode=demo")]
    [InlineData("agent=0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b&agent=0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b")]
    public void An_address_of_the_screen_that_names_what_there_is_not_asks_for_no_view(string query)
    {
        Assert.Null(ExperiencePages.Of(QueryOf($"/experience?{query}"), TradingMode.Live));
    }

    [Fact]
    public void A_choice_of_the_screen_that_is_empty_is_not_made_and_what_an_address_names_besides_is_not_gone_by()
    {
        // The forms send every choice, also one that was left as it starts: that is no choice.
        // A mode that is not chosen is the one that was chosen last on the device.
        Assert.Equal(ExperienceView.Usual, ExperiencePages.Of(QueryOf("/experience?role=&scope=&mode=&market=&tf=&agent=&period="), TradingMode.Live));
        Assert.Equal(
            ExperienceView.Usual with { Mode = TradingMode.Demo },
            ExperiencePages.Of(QueryOf("/experience?role=&scope=&mode=&market=&tf=&agent=&period="), TradingMode.Demo));

        // Each choice as it is written.
        Assert.Equal(
            new ExperienceView(
                Role.MarketAnalyst,
                StrengthScope.Own,
                TradingMode.Demo,
                Market.Spot,
                Timeframe.FourHours,
                TrackPeriod.Last7Days,
                Guid.Parse("0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"))
            {
                SaysMode = true,
            },
            ExperiencePages.Of(
                QueryOf("/experience?role=market-analyst&scope=you&mode=demo&market=spot&tf=4H&agent=0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b&period=7"),
                TradingMode.Live));

        // What an address says besides is no choice of the screen.
        Assert.Equal(ExperienceView.Usual, ExperiencePages.Of(QueryOf("/experience?sort=total&timeframe=1H"), TradingMode.Live));
    }

    [Fact]
    public void An_address_of_the_board_leads_to_the_scope_of_the_platform_with_its_choices()
    {
        Assert.Equal("/experience?scope=platform", BoardPages.MovedTo(new QueryCollection()));

        // The timeframe had another name in the address of the board, and has the one of the screen now.
        Assert.Equal(
            "/experience?scope=platform&role=risk-manager&mode=demo&market=spot&tf=1H&period=30",
            BoardPages.MovedTo(QueryOf("/experience/board?role=risk-manager&market=spot&timeframe=1H&mode=demo&period=30")));

        // A choice that named what there is not is handed on as it was, for the screen to find
        // it so: it has no page there either.
        Assert.Null(ExperiencePages.Of(QueryOf(BoardPages.MovedTo(QueryOf("/experience/board?mode=both"))), TradingMode.Live));
        Assert.Null(ExperiencePages.Of(QueryOf(BoardPages.MovedTo(QueryOf("/experience/board?role=strategist&role=risk-manager"))), TradingMode.Live));

        // And what it said besides is left behind.
        Assert.Equal("/experience?scope=platform&mode=live", BoardPages.MovedTo(QueryOf("/experience/board?mode=live&scope=you&agent=1")));
    }

    [Fact]
    public void A_row_of_the_table_of_strength_writes_its_measure_as_the_role_is_measured_and_its_strength_with_its_sign()
    {
        ModelStrength Row(Role role, RoleMeasure measure) => ModelStrength.Of(SampleModels.Claude, role, measure, minSamples: 20, damping: 20);

        // An analyst: the share of its calls that matched, which is its measure and a half. Its
        // strength is in percentage points: 12.5 points of 40 samples leave 8.3.
        foreach (var analyst in new[] { Role.MarketAnalyst, Role.SentimentAnalyst })
        {
            var called = Row(analyst, RoleMeasures.OfAnalyst(matched: 25, missed: 15));

            Assert.Equal("Direction hit rate", ExperiencePages.MeasureHeadingOf(analyst));
            Assert.Equal(
                ("40", "62.5% hit rate", "+8.3", "Strength +8.3 percentage points from 40 samples"),
                (
                    ExperiencePages.Samples(called),
                    ExperiencePages.MeasureOf(called),
                    ExperiencePages.StrengthOf(analyst, called.Score!.Value),
                    ExperiencePages.StrengthFrom(analyst, called.Score!.Value, called.Measure.Samples)));
        }

        // The Strategist: the average result of its plans, in R, and so its strength. A loss
        // says its sign with the minus of a figure.
        var planned = Row(Role.Strategist, new RoleMeasure(-0.42m, 60));

        Assert.Equal("Average result of plans", ExperiencePages.MeasureHeadingOf(Role.Strategist));
        Assert.Equal(
            ("60", "−0.42R average", "−0.32", "Strength -0.32 R from 60 samples"),
            (
                ExperiencePages.Samples(planned),
                ExperiencePages.MeasureOf(planned),
                ExperiencePages.StrengthOf(Role.Strategist, planned.Score!.Value),
                ExperiencePages.StrengthFrom(Role.Strategist, planned.Score!.Value, 60)));

        // The Risk Manager: what it approved less what it vetoed, with what its sample is made of.
        var reviewed = Row(Role.RiskManager, new RoleMeasure(1.5m, 30, new ReviewedPlans(Approved: 21, Vetoed: 9)));

        Assert.Equal("Value of its vetoes", ExperiencePages.MeasureHeadingOf(Role.RiskManager));
        Assert.Equal(
            ("30 (21 approved, 9 vetoed)", "+1.50R veto value", "+0.90"),
            (ExperiencePages.Samples(reviewed), ExperiencePages.MeasureOf(reviewed), ExperiencePages.StrengthOf(Role.RiskManager, reviewed.Score!.Value)));

        // What cannot be said is "Not available", and what rounds to nothing has no sign.
        Assert.Equal("Not available", ExperiencePages.MeasureOf(Row(Role.RiskManager, new RoleMeasure(null, 30, new ReviewedPlans(30, 0)))));
        Assert.Equal("0.00", ExperiencePages.StrengthOf(Role.Strategist, -0.004m));
        Assert.Equal("0.0", ExperiencePages.StrengthOf(Role.MarketAnalyst, 0.0004m));
        Assert.Equal("Strength +1 R from 1 sample", ExperiencePages.StrengthFrom(Role.Strategist, 1m, 1));
    }

    [Theory]
    [InlineData("0.34", "0.34", "100")]
    [InlineData("-0.17", "0.34", "50")]
    [InlineData("0.113", "0.34", "33.2")]
    [InlineData("0", "0.34", "0")]

    // A table of one strength of nothing has nothing to stand to.
    [InlineData("0", "0", "0")]
    public void The_bar_of_a_strength_is_as_wide_as_the_strength_stands_to_the_one_that_is_furthest_from_zero(
        string score, string furthest, string width)
    {
        Assert.Equal(
            width,
            ExperiencePages.BarWidth(
                decimal.Parse(score, System.Globalization.CultureInfo.InvariantCulture),
                decimal.Parse(furthest, System.Globalization.CultureInfo.InvariantCulture)));
    }

    [Fact]
    public void The_team_that_a_page_recommended_is_carried_by_its_form_and_read_back_and_what_no_page_wrote_is_a_team_of_no_role()
    {
        ScoredModel Scored(Role role, CatalogModel model) =>
            new(RoleStrength.Of(model, role, Market.Spot, Timeframe.OneHour, new RoleMeasure(0.5m, 40), minSamples: 20, damping: 20), TradingMode.Demo, Candidate: true);

        var other = SampleModels.Of("gemini", "Gemini", "gemini-test-model");
        var team = new Dictionary<Role, ScoredModel>
        {
            // Not in the order of the roles, which the form writes them in.
            [Role.RiskManager] = Scored(Role.RiskManager, other),
            [Role.MarketAnalyst] = Scored(Role.MarketAnalyst, SampleModels.Claude),
        };

        var carried = ExperiencePages.ShownAs(team);

        Assert.Equal($"market-analyst={SampleModels.Claude.Id},risk-manager={other.Id}", carried);
        Assert.Equal(
            new Dictionary<Role, Guid> { [Role.MarketAnalyst] = SampleModels.Claude.Id, [Role.RiskManager] = other.Id },
            ExperiencePages.ShownOf(carried));

        // A team of no role is carried as nothing.
        Assert.Equal(string.Empty, ExperiencePages.ShownAs(new Dictionary<Role, ScoredModel>()));

        // What no page wrote names no role: a form that brings it stores nothing.
        foreach (var made in new[]
                 {
                     null,
                     string.Empty,
                     "strategist",
                     $"Strategist={other.Id}",
                     $"strategist={other.Id:N}",
                     "strategist=1",
                     $"strategist={other.Id},strategist={SampleModels.Claude.Id}",
                     $"strategist={other.Id},risk-manager",
                     $"strategist={other.Id}=1",
                 })
        {
            Assert.Empty(ExperiencePages.ShownOf(made));
        }
    }

    [Fact]
    public void A_row_that_adds_up_markets_or_timeframes_says_that_it_goes_beyond_a_strength_score()
    {
        // With both chosen, a row is the strength score of the specification (FR-EXP-4).
        Assert.Equal(
            "Each row is the strength score of its model on Futures on 4H, from every sample, however old.",
            ExperiencePages.Pooled(Market.Futures, Timeframe.FourHours));

        // With either left open, it adds up, and says that nothing is recommended from it.
        Assert.StartsWith("Each row adds up every market and every timeframe, and every sample, however old.", ExperiencePages.Pooled(null, null));
        Assert.StartsWith("Each row adds up every timeframe on Spot, and every sample, however old.", ExperiencePages.Pooled(Market.Spot, null));
        Assert.StartsWith("Each row adds up every market on 1D, and every sample, however old.", ExperiencePages.Pooled(null, Timeframe.OneDay));

        foreach (var (market, timeframe) in new (Market?, Timeframe?)[] { (null, null), (Market.Spot, null), (null, Timeframe.OneDay) })
        {
            Assert.Contains(
                "A strength score is of one market and one timeframe, so such a row goes beyond one: nothing is recommended from it",
                ExperiencePages.Pooled(market, timeframe));
        }
    }

    [Theory]
    [InlineData("0.25", "+25 percentage points")]
    [InlineData("0.125", "+12.5 percentage points")]
    [InlineData("-0.5", "-50 percentage points")]
    [InlineData("-0.0345", "-3.5 percentage points")]
    [InlineData("0.0344", "+3.4 percentage points")]
    [InlineData("0", "0 percentage points")]

    // What rounds to nothing is written as nothing, without a sign.
    [InlineData("0.0004", "0 percentage points")]
    [InlineData("-0.0004", "0 percentage points")]
    public void A_measure_of_an_analyst_is_written_in_percentage_points_with_its_sign_and_one_decimal_place_at_the_most(
        string fraction, string written)
    {
        Assert.Equal(written, ExperiencePages.InPoints(decimal.Parse(fraction, System.Globalization.CultureInfo.InvariantCulture)));
    }

    [Fact]
    public void A_measure_and_a_score_are_written_in_the_unit_of_their_role()
    {
        RoleStrength Slice(Role role, RoleMeasure measure) =>
            RoleStrength.Of(SampleModels.Claude, role, Market.Spot, Timeframe.OneHour, measure, minSamples: 20, damping: 20);

        // An analyst is measured in a share above or below a half, and the two others in R.
        foreach (var analyst in new[] { Role.MarketAnalyst, Role.SentimentAnalyst })
        {
            var called = Slice(analyst, RoleMeasures.OfAnalyst(matched: 13, missed: 7));

            Assert.Equal(
                ("20", "+15 percentage points", "+7.5 percentage points"),
                (ExperiencePages.Samples(called), ExperiencePages.Measure(called), ExperiencePages.Score(called)));
        }

        var planned = Slice(Role.Strategist, new RoleMeasure(-0.42m, 60));

        Assert.Equal(("60", "-0.42 R", "-0.32 R"), (ExperiencePages.Samples(planned), ExperiencePages.Measure(planned), ExperiencePages.Score(planned)));

        // The sample of a Risk Manager says what it is made of.
        var reviewed = Slice(Role.RiskManager, new RoleMeasure(1.5m, 30, new ReviewedPlans(Approved: 21, Vetoed: 9)));

        Assert.Equal(
            ("30 (21 approved, 9 vetoed)", "+1.5 R", "+0.9 R"),
            (ExperiencePages.Samples(reviewed), ExperiencePages.Measure(reviewed), ExperiencePages.Score(reviewed)));

        // What cannot be said is "Not available", in either unit.
        var oneSided = Slice(Role.RiskManager, new RoleMeasure(null, 30, new ReviewedPlans(Approved: 30, Vetoed: 0)));

        Assert.Equal(("Not available", "Not available"), (ExperiencePages.Measure(oneSided), ExperiencePages.Score(oneSided)));
        Assert.Equal("Not available", ExperiencePages.InPoints(null));
    }

    [Fact]
    public void The_formula_is_written_with_the_damping_and_the_minimum_sample_of_the_configuration_file()
    {
        // The values of the specification, and others.
        Assert.Equal("Strength score = measure × n ÷ (n + 20), where n is the sample size.", ExperiencePages.StrengthFormula(damping: 20));
        Assert.Equal("Strength score = measure × n ÷ (n + 35), where n is the sample size.", ExperiencePages.StrengthFormula(damping: 35));

        // Beside the heading of the table of strength it is written as the reference design writes it.
        Assert.Equal("strength = measure × n ÷ (n + 20)", ExperiencePages.Formula(damping: 20));
        Assert.Equal("strength = measure × n ÷ (n + 35)", ExperiencePages.Formula(damping: 35));
        Assert.Equal("A slice of fewer than 20 samples says \"Not enough data\", and has no score.", ExperiencePages.EnoughExplained(minSamples: 20));
        Assert.Equal("Not enough data", ExperiencePages.NotEnoughData);
    }

    [Fact]
    public void What_the_scores_leave_out_is_said_in_words_and_nothing_is_said_of_nothing()
    {
        RoleStrengthView View(int awaiting = 0, int withoutCandles = 0, int open = 0, int withoutResult = 0) =>
            new(TradingMode.Demo, MinSamples: 20, Damping: 20, [], awaiting, withoutCandles, open, withoutResult);

        var nothing = View();

        Assert.Null(ExperiencePages.CallsAwaiting(nothing));
        Assert.Null(ExperiencePages.CallsWithoutCandles(nothing));
        Assert.Null(ExperiencePages.ShadowTradesOpen(nothing));
        Assert.Null(ExperiencePages.ShadowTradesWithoutResult(nothing));

        // One is written as one, and more as how many.
        Assert.StartsWith("1 call of an analyst is not counted yet:", ExperiencePages.CallsAwaiting(View(awaiting: 1)));
        Assert.StartsWith("12 calls of analysts are not counted yet:", ExperiencePages.CallsAwaiting(View(awaiting: 12)));
        Assert.StartsWith("1 call of an analyst is not counted:", ExperiencePages.CallsWithoutCandles(View(withoutCandles: 1)));
        Assert.StartsWith("3 calls of analysts are not counted:", ExperiencePages.CallsWithoutCandles(View(withoutCandles: 3)));
        Assert.StartsWith("1 vetoed plan is not counted yet:", ExperiencePages.ShadowTradesOpen(View(open: 1)));
        Assert.StartsWith("4 vetoed plans are not counted yet:", ExperiencePages.ShadowTradesOpen(View(open: 4)));
        Assert.StartsWith("1 vetoed plan is not counted, because", ExperiencePages.ShadowTradesWithoutResult(View(withoutResult: 1)));
        Assert.StartsWith("5 vetoed plans are not counted, because", ExperiencePages.ShadowTradesWithoutResult(View(withoutResult: 5)));
    }

    /// <summary>What an address says after its path, as a request brings it.</summary>
    private static QueryCollection QueryOf(string address) =>
        new(Microsoft.AspNetCore.WebUtilities.QueryHelpers.ParseQuery(new Uri("https://ecnanib.example" + address).Query)
            .ToDictionary(choice => choice.Key, choice => choice.Value));
}
