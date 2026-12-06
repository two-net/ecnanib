using System.Net;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.AiProviderGateway;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.BackgroundWork;
using Ecnanib.Platform.Performance;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Catalog;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Persistence;
using Ecnanib.Tests.Reliability;
using Ecnanib.Tests.Settings;
using Ecnanib.WebUi;
using Microsoft.AspNetCore.Hosting;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Npgsql;

namespace Ecnanib.Tests.Operator;

/// <summary>
/// An operator status screen shows scheduler health, queue depth, last catalog sync per
/// provider, Binance rate-limit usage, clock drift, table sizes, and error rates (FR-OPS-2).
/// These tests read the screen as an operator opens it. Who it opens for is in
/// <c>LayoutPageTests</c>, that it shows nothing of any user in <c>GlobalHaltTests</c>, and what
/// each reading is worked out from in the tests of the component that keeps it. With them the
/// screen shows where the calls to the AI providers are paused and where Binance is out
/// (NFR-REL-4). Before its readings it says whether the global halt is on, with the switch that
/// leads to the page of the halt (FR-OPS-3), and the readings that matter first, each as a tile.
/// </summary>
public class OperatorStatusPageTests
{
    private const string Ada = "ada@example.com";
    private const string Olive = "olive@example.com";

    // Between two quarter hours, so that no close is due as an application starts.
    private static readonly DateTimeOffset Morning = new(2026, 11, 16, 10, 7, 0, TimeSpan.Zero);
    private static readonly DateTimeOffset Quarter = new(2026, 11, 16, 10, 15, 0, TimeSpan.Zero);

    [Fact]
    public async Task The_screen_has_a_part_for_each_reading_and_says_of_when_it_is()
    {
        var clock = new TestClock(Morning);
        using var application = Application(clock);
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);
        var parsed = Parsed(page);

        // Its heading, and under it what the screen is for and whom.
        Assert.Equal("Operator", parsed.QuerySelector("main h1")?.TextContent.Trim());
        Assert.Equal(
            "System status and safety controls. Operators are the users listed in the configuration file.",
            parsed.QuerySelector("main .vh .sub")?.TextContent.Trim());

        // The global halt first, then the catalog syncs and the tables side by side, and then
        // the other readings of the requirement, each under a heading of its own. With them,
        // how available the service was (NFR-REL-1) and how long its screens took to answer
        // (NFR-PRF-1), the two that are held against a target, and where the calls to the AI
        // providers are paused and where Binance is out (NFR-REL-4).
        Assert.Equal(
            [
                "Global halt", "Catalog sync", "Table sizes", "Availability", "Response times of the screens", "Scheduler",
                "Queue of the cycles", "Calls to the AI providers", "Request limits of Binance", "Clock", "Outages of Binance",
                "Errors and warnings",
            ],
            parsed.QuerySelectorAll("main h2").Select(heading => heading.TextContent.Trim()));

        // The readings that matter first, each as a tile, by what it is of.
        Assert.Equal(
            ["Scheduler", "Cycles in progress", "Binance request budget", "Clock drift", "Role calls that failed"],
            parsed.QuerySelectorAll("main .tiles .tile .mut").Select(label => label.TextContent.Trim()));

        // It says of when it is, in the time zone of whoever reads it, and which of its
        // readings are of the one instance that answered. No row says the change of how the
        // service stands, so the screen follows no subject: it carries the one part that has
        // it ask for itself again as time passes, while it is open (FR-OPS-2, FR-NTF-2).
        Assert.Contains("This is how the service stood on 16 November 2026, 10:07:00 UTC.", page);
        Assert.Contains("are kept in memory by the instance that answered this page", page);
        Assert.Single(System.Text.RegularExpressions.Regex.Matches(
            parsed.QuerySelector("main")!.InnerHtml, "<!--Blazor:\\{\"type\":\"server\"[^>]*-->"));

        // Every table has a name, which a screen reader says and the page does not show, and
        // scrolls in a part of its own, which the heading of its reading names.
        Assert.All(parsed.QuerySelectorAll("main table"), table =>
        {
            var scrolls = table.ParentElement!;

            Assert.Equal("tbl", table.ClassName);
            Assert.Equal("visually-hidden", table.QuerySelector("caption")?.ClassName);
            Assert.Equal("region", scrolls.GetAttribute("role"));
            Assert.Equal("0", scrolls.GetAttribute("tabindex"));
            Assert.Equal(scrolls.ParentElement?.Children.First(child => child.LocalName == "h2").Id, scrolls.GetAttribute("aria-labelledby"));
        });

        // And nothing can be done on it: what an operator does is on a page that it leads to,
        // from the head of the screen.
        Assert.Empty(parsed.QuerySelectorAll("main form, main button"));
        Assert.Equal(
            [
                (WebUiModule.OperatorAccountsPath, "Disable or enable an account"),
                (WebUiModule.OperatorCatalogSyncPath, "Sync the model catalog"),
                (WebUiModule.OperatorMaintenancePath, "Maintenance"),
            ],
            parsed.QuerySelectorAll("main .vh .acts a.btn").Select(link => (link.GetAttribute("href")!, link.TextContent.Trim())));
        Assert.Contains("What an operator does is on a page of its own, which records it.", page);
    }

    [Fact]
    public async Task The_global_halt_is_said_with_a_switch_that_sends_nothing_and_leads_to_the_page_of_the_halt()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        var off = Parsed(await client.PageAsync(WebUiModule.OperatorStatusPath));
        var panel = off.GetElementById("o-halt-h")?.Closest("section") ?? throw new Xunit.Sdk.XunitException("The screen has no part for the halt.");

        // What the halt does, and that a change of it is recorded.
        Assert.Equal("Global halt", off.GetElementById("o-halt-h")?.TextContent.Trim());
        Assert.Equal(
            "While it is on, no agent opens a new position. Open positions stay managed and protected. Every change is recorded in the audit trail.",
            panel.QuerySelector("p.fine")?.TextContent.Trim());

        // The halt was never switched: it is off, in a word and by the switch.
        var theSwitch = Assert.Single(off.QuerySelectorAll("main input"));

        Assert.Equal("Off", off.GetElementById("o-halt-t")?.TextContent.Trim());
        Assert.Equal("o-halt", theSwitch.Id);
        Assert.Equal("checkbox", theSwitch.GetAttribute("type"));
        Assert.Equal("sw", theSwitch.ClassName);
        Assert.False(theSwitch.HasAttribute("checked"));

        // The switch is named by the heading and by its state, and described by what the halt does.
        Assert.Equal("o-halt-h o-halt-t", theSwitch.GetAttribute("aria-labelledby"));
        Assert.Equal(panel.QuerySelector("p.fine")?.Id, theSwitch.GetAttribute("aria-describedby"));
        Assert.Equal("o-halt", panel.QuerySelector("label")?.GetAttribute("for"));

        // It switches nothing itself: it is in no form and has no name, so no browser sends it.
        // It names the page of the halt, which the script of the frame opens over this one, and
        // where no script runs the link beside it leads there (FR-OPS-3, FR-OPS-5).
        Assert.Null(theSwitch.Closest("form"));
        Assert.False(theSwitch.HasAttribute("name"));
        Assert.False(theSwitch.HasAttribute("form"));
        Assert.Equal(WebUiModule.GlobalHaltPath, theSwitch.GetAttribute("data-modal"));

        var link = panel.QuerySelector("noscript a") ?? throw new Xunit.Sdk.XunitException("The halt has no link for a browser without scripts.");

        Assert.Equal(WebUiModule.GlobalHaltPath, link.GetAttribute("href"));
        Assert.Equal("Change the global halt", link.TextContent.Trim());

        // An operator switches the halt on, on its page. The screen then says that it is on.
        await client.SubmitAsync(WebUiModule.GlobalHaltPath, "halt-on");

        var on = Parsed(await client.PageAsync(WebUiModule.OperatorStatusPath));

        Assert.Equal("On", on.GetElementById("o-halt-t")?.TextContent.Trim());
        Assert.True(on.GetElementById("o-halt")?.HasAttribute("checked"));

        // And off again.
        await client.SubmitAsync(WebUiModule.GlobalHaltPath, "halt-off");

        var again = Parsed(await client.PageAsync(WebUiModule.OperatorStatusPath));

        Assert.Equal("Off", again.GetElementById("o-halt-t")?.TextContent.Trim());
        Assert.False(again.GetElementById("o-halt")?.HasAttribute("checked"));
    }

    [Fact]
    public async Task The_tiles_say_a_service_that_nothing_was_asked_of_yet()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);
        await Wait.UntilAsync(
            () => StoredJob.Of(application.Database, CatalogApplication.Job)?.Outcome == "Succeeded", "the first run of the job that syncs the catalog");

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // No job is overdue and none failed: the scheduler is healthy, with the dot that says so.
        var scheduler = TileOf(page, "Scheduler");

        Assert.Equal("Healthy", scheduler.Figure);
        Assert.NotNull(scheduler.Tile.QuerySelector(".tv2 .hb[aria-hidden='true']"));
        Assert.Equal("Candle closes and cycles run in one process", scheduler.Under);

        // No close is under way, and no agent runs.
        var cycles = TileOf(page, "Cycles in progress");

        Assert.Equal("0", cycles.Figure);
        Assert.Equal("No agent running", cycles.Under);

        // No test reaches Binance: nothing of its limits is used, and the meter is empty.
        var budget = TileOf(page, "Binance request budget");

        Assert.Equal("0% of the limit", budget.Figure);
        Assert.Equal("meter", budget.Tile.QuerySelector(".meter")?.ClassName);
        Assert.Equal("0", budget.Tile.QuerySelector(".meter > i")?.GetAttribute("data-w"));
        Assert.Equal("Limits are per IP address, shared by all users", budget.Under);

        // No clock of Binance was read, so no drift is known. The tolerance is the one of the
        // configuration file, which is 400 milliseconds in the file of the tests.
        var drift = TileOf(page, "Clock drift");

        Assert.Equal("Not known", drift.Figure);
        Assert.Equal("Tolerance 400 ms for signed requests", drift.Under);

        // No role was called: there is no share of the calls to say, and none is said.
        var calls = TileOf(page, "Role calls that failed");

        Assert.Equal("n/a", calls.Figure);
        Assert.Equal("No role was called in the last 24 hours", calls.Under);
    }

    [Fact]
    public async Task The_tiles_say_the_load_the_limit_that_is_nearest_the_largest_drift_and_the_share_of_calls_that_failed()
    {
        var load = new StandInLoad { Said = new CycleLoad(Quarter, AwaitingCandles: 1, Queued: 2, Running: 4) };
        var agents = new StandInAgents { Count = 3 };
        var rates = new StandInRates { Said = new RoleCallRate(TimeSpan.FromHours(24), Calls: 250, Failed: 2) };

        // Two limits, of which the second is the one that is nearest to being used up: 2,520 of
        // the 3,600 that the service allows itself, which is 70 percent.
        var limits = new StandInLimits
        {
            Said =
            [
                new ExchangeLimitUsage("Spot", TradingMode.Live, Limit: 6000, Allowed: 3600, Used: 360, Reported: null, ReportedAt: null, Waiting: 0, HeldUntil: null),
                new ExchangeLimitUsage("Futures", TradingMode.Live, Limit: 6000, Allowed: 3600, Used: 2520, Reported: null, ReportedAt: null, Waiting: 0, HeldUntil: null),
            ],
        };

        // Three clocks: one ahead, one further behind, and one that was not read.
        var clocks = new StandInClock
        {
            Said =
            [
                Read(Market.Spot, TradingMode.Live, 18.2),
                Read(Market.Futures, TradingMode.Live, -24.4),
                Read(Market.Futures, TradingMode.Demo, null),
            ],
        };

        using var application = Application(
            new TestClock(Morning),
            services: services => services
                .AddSingleton<ICycleLoad>(load)
                .AddSingleton<IRunningAgents>(agents)
                .AddSingleton<IRoleCallRates>(rates)
                .AddSingleton<IExchangeLimits>(limits)
                .AddSingleton<IExchangeClock>(clocks));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // The cycles that run, and under them the agents that run, as a number alone, with the
        // cycles of the close that still wait for their candles or for a place.
        var cycles = TileOf(page, "Cycles in progress");

        Assert.Equal("4", cycles.Figure);
        Assert.Equal("3 agents running, 3 cycles queued", cycles.Under);

        // The limit that is nearest to being used up, in the figure and in the meter, which
        // says with its colour as well that more than 60 percent is used.
        var budget = TileOf(page, "Binance request budget");

        Assert.Equal("70% of the limit", budget.Figure);
        Assert.Equal("meter warn", budget.Tile.QuerySelector(".meter")?.ClassName);
        Assert.Equal("70", budget.Tile.QuerySelector(".meter > i")?.GetAttribute("data-w"));

        // The largest drift, whichever way, in whole milliseconds, and the tolerance of the readings.
        var drift = TileOf(page, "Clock drift");

        Assert.Equal("24 ms", drift.Figure);
        Assert.Equal("Tolerance 1,000 ms for signed requests", drift.Under);

        // Two of 250 calls failed, which is 0.8 percent, over the 24 hours that are counted.
        var calls = TileOf(page, "Role calls that failed");

        Assert.Equal("0.8%", calls.Figure);
        Assert.Equal("2 of 250 calls of every agent in the last 24 hours", calls.Under);

        static ExchangeClockDrift Read(Market market, TradingMode environment, double? milliseconds) =>
            new(
                market,
                environment,
                milliseconds is null ? ExchangeClockState.Unknown : ExchangeClockState.Within,
                milliseconds is { } ahead ? TimeSpan.FromMilliseconds(ahead) : null,
                milliseconds is null ? null : TimeSpan.FromMilliseconds(12),
                milliseconds is null ? null : Morning,
                TimeSpan.FromSeconds(1));
    }

    [Fact]
    public async Task The_availability_says_each_month_with_its_figure_held_against_the_target()
    {
        var clock = new TestClock(Morning);
        using var application = Application(clock);
        using var client = await OperatorAsync(application);

        // The service was up from September on, but for four hours on the 10th of October, of
        // which the first hour and a half were maintenance that was announced in advance.
        var october = new DateTimeOffset(2026, 10, 1, 0, 0, 0, TimeSpan.Zero);

        StoredUpSpan.Give(application.Database, october.AddDays(-6), october.AddDays(9));
        StoredUpSpan.Give(application.Database, october.AddDays(9).AddHours(4), Morning);
        StoredMaintenance.Give(application.Database, october.AddDays(9), october.AddDays(9).AddMinutes(90), announcedAt: october);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // The target is the one of the configuration file, which is 99.9% in the file of the tests.
        Assert.Contains(SaidIn(page, "status-availability"), said => said.Contains("held against a target of 99.9%.", StringComparison.Ordinal));
        Assert.Equal(
            ["Month", "Availability", "Target", "Down", "Maintenance left out", "Measured"],
            ColumnsOf(page, "status-availability"));

        // The month that runs, and the one before it. October was to be up for 742 and a half
        // hours, and was down for two and a half of them: 99.663%, cut and not rounded.
        Assert.Equal(
            [
                ["November 2026", "100%", "Met", "None", "None", "From 1 November 2026, 00:00 UTC to 16 November 2026, 10:07 UTC"],
                ["October 2026", "99.663%", "Missed", "2 h 30 min", "1 h 30 min", "From 1 October 2026, 00:00 UTC to 1 November 2026, 00:00 UTC"],
            ],
            RowsOf(page, "status-availability"));
    }

    [Fact]
    public async Task A_month_that_nothing_was_measured_of_is_said_as_not_known_and_as_no_figure()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        // No application of a test says by itself that it is up, so nothing was measured.
        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            [
                ["November 2026", "Not known", "Not known", "Not known", "Not known", "Nothing of it was measured"],
                ["October 2026", "Not known", "Not known", "Not known", "Not known", "Nothing of it was measured"],
            ],
            RowsOf(page, "status-availability"));
    }

    [Fact]
    public async Task The_response_times_say_each_screen_with_its_figures_held_against_the_target()
    {
        // What the instance measured, as the test says it: every screen together, three screens
        // by their routes, and the screens that are not told apart.
        var measured = new StandInScreenTimes
        {
            Said = new ScreenTimesReading(
                Morning.AddHours(-30),
                new ScreenTimes(null, Times(1250, 1230, 150), Times(20_480, 19_300, 400)),
                [
                    new ScreenTimes("/agents/{Id:guid}/state", Times(50, 50, 75), Times(900, 840, 500)),
                    new ScreenTimes("/dashboard", Times(1200, 1180, 150), Times(19_500, 18_525, 300)),
                    new ScreenTimes("/usage", Times(0, 0, null), new AnswerTimes(3, 0, null, BeyondLongest: true)),
                    new ScreenTimes(null, Times(0, 0, null), Times(77, 77, 5)),
                ]),
        };

        using var application = Application(new TestClock(Morning), services: services => services.AddSingleton<IScreenTimes>(measured));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);
        var said = string.Join(" ", SaidIn(page, "status-screens"));

        // What it is held to, where it is measured, what counts, and since when.
        Assert.Contains("held against a target: 95 of 100 answers within 300 milliseconds.", said);
        Assert.Contains("It is measured at the server", said);
        Assert.Contains("This instance measures since it started, on 15 November 2026, 04:07 UTC.", said);

        Assert.Equal(
            [
                "Screen", "Shown, last hour", "95 of 100 within, last hour", "Target, last hour", "Shown, last 24 hours",
                "95 of 100 within, last 24 hours", "Target, last 24 hours",
            ],
            ColumnsOf(page, "status-screens"));

        // All screens first, then each by its route. A span in which nothing was shown is not
        // known, and is neither met nor missed. The target is met by 95 of 100 exactly: 18,525
        // of 19,500.
        Assert.Equal(
            [
                ["All screens", "1,250", "150 milliseconds", "Met", "20,480", "400 milliseconds", "Missed"],
                ["/agents/{Id:guid}/state", "50", "75 milliseconds", "Met", "900", "500 milliseconds", "Missed"],
                ["/dashboard", "1,200", "150 milliseconds", "Met", "19,500", "300 milliseconds", "Met"],
                ["/usage", "0", "Not known", "Not known", "3", "More than a minute", "Missed"],
                ["Other screens", "0", "Not known", "Not known", "77", "5 milliseconds", "Met"],
            ],
            RowsOf(page, "status-screens"));

        static AnswerTimes Times(long count, long within, int? milliseconds) =>
            new(count, within, milliseconds is { } known ? TimeSpan.FromMilliseconds(known) : null, BeyondLongest: false);
    }

    [Fact]
    public async Task The_response_times_are_those_of_the_screens_that_the_instance_showed()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        await client.PageAsync(WebUiModule.OperatorStatusPath);
        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // The screen itself, which was shown once before this answer, and the page that the
        // operator signed in on: each by its route, after all of them together.
        var rows = RowsOf(page, "status-screens");

        Assert.Equal("All screens", rows[0][0]);
        Assert.Equal("1", Assert.Single(rows, row => row[0] == WebUiModule.OperatorStatusPath)[1]);
        Assert.Contains(rows, row => row[0] == SessionAuthentication.SignInPath);
        Assert.All(rows, row => Assert.Matches(@"^(Met|Missed)$", row[3]));
    }

    [Fact]
    public async Task The_scheduler_says_each_job_with_its_schedule_and_its_latest_run()
    {
        var clock = new TestClock(Morning);
        using var application = Application(clock);
        using var client = await OperatorAsync(application);
        await Wait.UntilAsync(
            () => StoredJob.Of(application.Database, CatalogApplication.Job)?.Outcome == "Succeeded", "the first run of the job that syncs the catalog");

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // The two jobs that every application of a test has. The catalog is synced as the
        // work starts, and the keys are checked on the hour, which has not come.
        Assert.Equal(
            [
                ["catalog-sync", "Every 12 hours", "16 November 2026, 10:07:00 UTC", "16 November 2026, 10:07:00 UTC", "Succeeded", "16 November 2026, 22:07:00 UTC"],
                ["key-validation", "Every hour, on the UTC clock", "No run yet", "None", "No run yet", "Due at once"],
            ],
            RowsOf(page, "status-scheduler"));
        Assert.Contains("No job is overdue.", SaidIn(page, "status-scheduler"));

        // The names of the jobs are words of the code, and are written as such.
        Assert.Equal(["catalog-sync", "key-validation"], PartOf(page, "status-scheduler").QuerySelectorAll("tbody th[scope='row'] code").Select(job => job.TextContent));
    }

    [Fact]
    public async Task The_scheduler_says_a_job_whose_run_is_overdue_and_one_that_this_version_does_not_have()
    {
        var database = PostgresServer.CreateDatabase();
        database.Migrate();

        // Another instance holds the background work, as far as the database can tell, and runs
        // nothing: so the runs below are the latest that there are.
        using var other = database.Open();
        using (var take = new NpgsqlCommand("SELECT pg_advisory_lock(@key)", other))
        {
            take.Parameters.AddWithValue("key", BackgroundJobs.LockKey);
            take.ExecuteNonQuery();
        }

        database.Execute(
            """
            INSERT INTO background_jobs (name, last_started_at, last_finished_at, last_outcome) VALUES
                ('catalog-sync', '2026-11-15 10:07:00+00', '2026-11-15 10:07:02+00', 'Failed'),
                ('key-validation', '2026-11-16 09:00:00+00', NULL, NULL),
                ('a-job-of-an-earlier-version', '2026-11-01 00:00:00+00', '2026-11-01 00:00:01+00', 'Stopped')
            """);

        using var application = Application(new TestClock(Morning), database);
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            [
                // Due half a day after its start, which is long past.
                ["catalog-sync", "Every 12 hours", "15 November 2026, 10:07:00 UTC", "15 November 2026, 10:07:02 UTC",
                    "Failed. The error is in the log.", "Overdue since 15 November 2026, 22:07:00 UTC"],

                // A run with no end is still going, or was cut off: the screen says both.
                ["key-validation", "Every hour, on the UTC clock", "16 November 2026, 09:00:00 UTC", "No end recorded",
                    "Still going, or cut off", "Overdue since 16 November 2026, 10:00:00 UTC"],

                // Last, and with no schedule to be late for.
                ["a-job-of-an-earlier-version", "Not a job of this version", "1 November 2026, 00:00:00 UTC", "1 November 2026, 00:00:01 UTC",
                    "Stopped by the application", "Not known"],
            ],
            RowsOf(page, "status-scheduler"));

        Assert.Contains(
            "2 jobs are overdue: no instance runs the background work, a run outlasts its schedule, or the work has just started and still settles and reconciles first.",
            SaidIn(page, "status-scheduler"));

        // The tile of the scheduler says what is wrong in words, and has no dot that says
        // healthy: two jobs are overdue, and the latest run of one job of this version failed.
        var scheduler = TileOf(page, "Scheduler");

        Assert.Equal("2 overdue, 1 failed", scheduler.Figure);
        Assert.Null(scheduler.Tile.QuerySelector(".hb"));
    }

    [Fact]
    public async Task The_queue_says_the_cycles_of_the_close_that_is_under_way()
    {
        using var cycles = new CyclesApplication(Quarter, maxPerProvider: 1, settings: Operators);
        using var client = await OperatorAsync(cycles.Application);

        // Between two closes there is no queue.
        var before = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Contains("No close is under way: the cycles of the last close are over, or this instance stands by.", SaidIn(before, "status-queue"));
        Assert.Empty(RowsOf(before, "status-queue"));

        // Three cycles of one provider, of which one runs at a time, and the first does not end.
        cycles.Agents!.Give(Guid.NewGuid());
        cycles.Agents.Give(Guid.NewGuid());
        cycles.Agents.Give(Guid.NewGuid());
        cycles.Cycles.Holds = true;
        var run = cycles.RunAsync(Quarter);
        await cycles.Cycles.StartedAsync(1);
        await Wait.UntilAsync(() => cycles.Application.CycleLoad.Now() is { Queued: 2, Running: 1 }, "the two cycles that wait for the first");

        var during = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            ["Close", "Waiting for candles", "Waiting for a place", "Running"],
            ColumnsOf(during, "status-queue"));
        Assert.Equal([["16 November 2026, 10:15 UTC", "0", "2", "1"]], RowsOf(during, "status-queue"));

        // The tile says the cycle that runs, and under it the three agents that run, as a
        // number, with the two cycles that wait.
        var tile = TileOf(during, "Cycles in progress");

        Assert.Equal("1", tile.Figure);
        Assert.Equal("3 agents running, 2 cycles queued", tile.Under);

        // The queue names no user and no agent: it is numbers, and the time of the close.
        Assert.All(cycles.Cycles.Started, cycle => Assert.DoesNotContain(cycle.Agent.Id.ToString(), during));

        cycles.Cycles.ReleaseAll();
        await run.Within();

        Assert.Empty(RowsOf(await client.PageAsync(WebUiModule.OperatorStatusPath), "status-queue"));
    }

    [Fact]
    public async Task The_catalog_syncs_say_the_latest_sync_of_each_provider_and_the_latest_that_succeeded()
    {
        var clock = new TestClock(Morning);
        using var application = Application(clock, settings: file => Operators(file).WithCatalogKey());
        using var client = await OperatorAsync(application);
        await Wait.UntilAsync(
            () => StoredJob.Of(application.Database, CatalogApplication.Job)?.Outcome == "Succeeded", "the sync of the start");

        var synced = await client.PageAsync(WebUiModule.OperatorStatusPath);
        var part = PartOf(synced, "status-catalog");

        // Beside its heading, the part leads to the catalog itself.
        Assert.Equal("Catalog sync", part.QuerySelector("h2")?.TextContent.Trim());
        Assert.Equal("Open the catalog", part.QuerySelector($"a[href='{WebUiModule.CatalogPath}']")?.TextContent.Trim());

        Assert.Equal(["Provider", "Last result", "Models"], ColumnsOf(synced, "status-catalog"));

        // The file holds a key of the service for Claude alone, so its catalog was synced as the
        // application started: what the sync changed, when it started and why, and the models
        // that the catalog holds of it. The others are synced when a user's key is checked, and
        // none was: no run, and no model.
        Assert.Equal(
            [
                ["Claude", "2 models added 16 November 2026, 10:07 UTC, on the schedule", "2"],
                ["Gemini", "No run yet", "0"],
                ["GPT", "No run yet", "0"],
                ["Grok", "No run yet", "0"],
            ],
            RowsOf(synced, "status-catalog"));

        // Each provider has the mark of its models before its name, which a screen reader
        // passes over: the name says it.
        Assert.Equal(
            ["claude=Cl", "gemini=Ge", "gpt=Gp", "grok=Gk"],
            part.QuerySelectorAll("tbody th[scope='row'] .pc.sm[aria-hidden='true']").Select(mark => $"{mark.GetAttribute("data-p")}={mark.TextContent}"));
        Assert.Empty(part.QuerySelectorAll("tbody .dn"));

        // A later sync fails. It is the latest: the part says why it failed, in red as well as
        // in words, and that the sync before it is what the catalog holds, with its models.
        application.ModelLists.Answer = (_, _) => StandInModelLists.Ended(AiModelListOutcome.AuthenticationFailed);
        clock.Set(Morning.AddMinutes(20));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        var failed = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            ["Claude", "Sync failed: the provider refused the key. The existing catalog was kept. 16 November 2026, 10:27 UTC, on demand. " +
                "The catalog holds the sync of 16 November 2026, 10:07 UTC.", "2"],
            RowsOf(failed, "status-catalog")[0]);
        Assert.Equal(
            "Sync failed: the provider refused the key. The existing catalog was kept.",
            Assert.Single(PartOf(failed, "status-catalog").QuerySelectorAll("tbody .dn")).TextContent.Trim());

        // The key of the service is not shown (FR-OPS-5).
        Assert.DoesNotContain(SettingsJson.CatalogKey, failed);
    }

    [Fact]
    public async Task The_request_limits_and_the_clock_say_how_the_service_stands_with_Binance()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            ["Limit", "Environment", "Used", "Allowed to the service", "Limit of Binance", "Counted by Binance", "Calls waiting", "Held back"],
            ColumnsOf(page, "status-limits"));

        // Each limit of the gateway, on the real exchange and then in the test environment, with
        // the 60 percent of it that the file of the tests allows the service. No test reaches
        // Binance, so nothing is used, and Binance has said nothing.
        Assert.Equal(
            [
                ["Spot", "Live", "0, which is 0 percent of what is allowed", "3,600", "6,000", "Not said yet", "0", "No"],
                ["Spot", "Demo", "0, which is 0 percent of what is allowed", "3,600", "6,000", "Not said yet", "0", "No"],
                ["Futures", "Live", "0, which is 0 percent of what is allowed", "1,440", "2,400", "Not said yet", "0", "No"],
                ["Futures", "Demo", "0, which is 0 percent of what is allowed", "1,440", "2,400", "Not said yet", "0", "No"],
                ["Key permissions", "Live", "0, which is 0 percent of what is allowed", "7,200", "12,000", "Not said yet", "0", "No"],
            ],
            RowsOf(page, "status-limits"));

        Assert.Equal(
            ["Market", "Environment", "State", "Drift", "Round trip", "Read", "Tolerance"],
            ColumnsOf(page, "status-clock"));

        // The application of a test does not read Binance's clocks, so none was read: the screen
        // says that, and what follows from it, and no drift of nothing.
        Assert.Equal(
            [
                ["Spot", "Live", "Not read: new entries are paused", "Not known", "Not known", "Not read yet", "400 milliseconds"],
                ["Spot", "Demo", "Not read: new entries are paused", "Not known", "Not known", "Not read yet", "400 milliseconds"],
                ["Futures", "Live", "Not read: new entries are paused", "Not known", "Not known", "Not read yet", "400 milliseconds"],
                ["Futures", "Demo", "Not read: new entries are paused", "Not known", "Not known", "Not read yet", "400 milliseconds"],
            ],
            RowsOf(page, "status-clock"));
    }

    [Fact]
    public async Task The_calls_to_the_AI_providers_and_the_outages_of_Binance_say_where_something_is_paused()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            ["Provider", "Calls", "Failures in a row", "Pauses in a row", "Keys that it refuses", "Of them paused now"],
            ColumnsOf(page, "status-ai-calls"));

        // Each provider of the file, by what it is called. Nothing has failed: the calls are made.
        Assert.Equal(
            [
                ["Claude", "Made", "0", "0", "0", "0"],
                ["Gemini", "Made", "0", "0", "0", "0"],
                ["GPT", "Made", "0", "0", "0", "0"],
                ["Grok", "Made", "0", "0", "0", "0"],
            ],
            RowsOf(page, "status-ai-calls"));

        Assert.Equal(
            ["Market", "Environment", "State", "Calls in a row without an answer", "Last answered"],
            ColumnsOf(page, "status-outages"));

        // Each market in each environment. No test reaches Binance, and none has called it here:
        // it has answered nothing, and has left nothing without an answer either.
        Assert.Equal(
            [
                ["Spot", "Live", "Answers", "0", "Not since the start"],
                ["Spot", "Demo", "Answers", "0", "Not since the start"],
                ["Futures", "Live", "Answers", "0", "Not since the start"],
                ["Futures", "Demo", "Answers", "0", "Not since the start"],
            ],
            RowsOf(page, "status-outages"));
    }

    [Fact]
    public async Task A_provider_whose_calls_are_paused_and_a_market_where_Binance_is_out_are_said_with_what_follows()
    {
        var pauses = new StandInPauses
        {
            Said =
            [
                new CallPause(new AiProviderCode("claude"), Failures: 6, Trips: 2, Morning.AddSeconds(80), KeysInTrouble: 0, KeysPaused: 0),
                new CallPause(new AiProviderCode("gemini"), Failures: 7, Trips: 1, PausedUntil: null, KeysInTrouble: 0, KeysPaused: 0),
                new CallPause(new AiProviderCode("gpt"), Failures: 0, Trips: 0, PausedUntil: null, KeysInTrouble: 3, KeysPaused: 2),
            ],
        };
        var outages = new StandInAnswers
        {
            Said =
            [
                new ExchangeAnswers(Market.Spot, TradingMode.Live, Unanswered: 0, OutageSince: null, AnsweredAt: Morning.AddSeconds(-5)),
                new ExchangeAnswers(Market.Futures, TradingMode.Live, Unanswered: 12, OutageSince: Morning.AddMinutes(-3), AnsweredAt: Morning.AddMinutes(-4)),
            ],
        };

        using var application = Application(
            new TestClock(Morning),
            services: services => services.AddSingleton<ICallPauses>(pauses).AddSingleton<IExchangeOutages>(outages));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // A state is said in words, with what follows from it, and a key is a number alone.
        Assert.Equal(
            [
                ["Claude", "Paused until 16 November 2026, 10:08:20 UTC: the provider left calls without an answer", "6", "2", "0", "0"],
                ["Gemini", "Made again after a pause: the next failure pauses them again", "7", "1", "0", "0"],
                ["GPT", "Made", "0", "0", "3", "2"],
            ],
            RowsOf(page, "status-ai-calls"));

        Assert.Equal(
            [
                ["Spot", "Live", "Answers", "0", "16 November 2026, 10:06:55 UTC"],
                ["Futures", "Live", "Out since 16 November 2026, 10:04:00 UTC: new entries are paused", "12", "16 November 2026, 10:03:00 UTC"],
            ],
            RowsOf(page, "status-outages"));
    }

    [Fact]
    public async Task The_tables_say_what_each_takes_the_largest_first()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);
        var tables = RowsOf(page, "status-tables");
        var said = string.Join(" ", SaidIn(page, "status-tables"));

        Assert.Equal("Table sizes", PartOf(page, "status-tables").QuerySelector("h2")?.TextContent.Trim());
        Assert.Equal("No table is partitioned", PartOf(page, "status-tables").QuerySelector("h2 + .fine")?.TextContent.Trim());
        Assert.Equal(["Table", "Rows", "Size", "Retention"], ColumnsOf(page, "status-tables"));

        // Every table of the database, each once, with how many rows the database estimates
        // that it holds, which the part says is no count, and with a size in a unit.
        using var context = application.Database.Context();
        var expected = context.Model.GetEntityTypes().Select(entity => entity.GetTableName()!).Append("__EFMigrationsHistory").Distinct();

        Assert.Equal(expected.Order(StringComparer.Ordinal), tables.Select(table => table[0]).Order(StringComparer.Ordinal));
        Assert.All(tables, table => Assert.Matches(@"^([\d,]+|Not known)$", table[1]));
        Assert.All(tables, table => Assert.Matches(@"^[\d,]+(\.\d)? (bytes|kB|MB|GB)$", table[2]));
        Assert.Contains("The rows are what the database estimates, and no count.", said);

        // The largest first: a size in a larger unit never follows one in a smaller.
        string[] units = ["GB", "MB", "kB", "bytes"];
        var order = tables.Select(table => Array.IndexOf(units, table[2].Split(' ')[1])).ToList();
        Assert.Equal(order.Order(), order);

        Assert.Matches($@"The {tables.Count} tables take [\d,]+(\.\d)? (kB|MB|GB) together\.", said);

        // How long the rows of each table are kept, by the days of the configuration file,
        // which keeps what a role answered for 30 days, the record of a cycle for 180, a
        // notification for 45, and an event of the audit trail for 365 in the file of the
        // tests (NFR-DAT-5). What hangs on a cycle goes with it. The equity over time is
        // thinned and not deleted, and no job deletes from any other table.
        var retention = tables.ToDictionary(table => table[0], table => table[3]);

        Assert.Equal("30 days", retention["role_outputs"]);
        Assert.Equal("180 days", retention["decision_cycles"]);
        Assert.Equal("180 days", retention["risk_checks"]);
        Assert.Equal("180 days", retention["risk_check_rules"]);
        Assert.Equal("180 days", retention["analyst_calls"]);
        Assert.Equal("180 days", retention["shadow_trades"]);
        Assert.Equal("45 days", retention["notifications"]);
        Assert.Equal("365 days", retention["audit_events"]);
        Assert.Equal("One a day after 90 days", retention["equity_snapshots"]);

        string[] kept = ["orders", "fills", "positions", "lessons", "users", "agents"];

        Assert.All(kept, table => Assert.Equal("Kept", retention[table]));
        Assert.Equal(9, retention.Values.Count(how => how != "Kept"));
    }

    [Fact]
    public async Task The_errors_and_warnings_are_counted_by_the_area_that_logged_them()
    {
        using var application = Application(new TestClock(Morning));
        using var client = await OperatorAsync(application);

        var quiet = await client.PageAsync(WebUiModule.OperatorStatusPath);

        // It says since when it counts, and nothing of the application's own was counted yet.
        Assert.Contains("It counts since it started, on 16 November 2026, 10:07 UTC.", string.Join(" ", SaidIn(quiet, "status-problems")));
        Assert.DoesNotContain(RowsOf(quiet, "status-problems"), area => area[0] == "Accounts");

        // A user who is no operator asks for the screen twice, and is refused: Accounts logs a
        // warning each time (NFR-SEC-3).
        await application.RegisterVerifiedAsync(Ada);
        using var user = application.CreateClient();
        await user.SignInAsync(Ada);

        for (var asked = 0; asked < 2; asked++)
        {
            using var refused = await user.GetAsync(WebUiModule.OperatorStatusPath, TestContext.Current.CancellationToken);
            Assert.Equal(HttpStatusCode.Forbidden, refused.StatusCode);
        }

        var page = await client.PageAsync(WebUiModule.OperatorStatusPath);

        Assert.Equal(
            ["Area", "Errors, last hour", "Warnings, last hour", "Errors, last 24 hours", "Warnings, last 24 hours"],
            ColumnsOf(page, "status-problems"));
        Assert.Equal(["Accounts", "0", "2", "0", "2"], Assert.Single(RowsOf(page, "status-problems"), area => area[0] == "Accounts"));

        // A count holds nothing of what was logged: not who was refused, and not what.
        Assert.DoesNotContain("was refused", page);
    }

    private static AccountsApplication Application(
        TestClock clock,
        TestDatabase? database = null,
        Func<SettingsJson, SettingsJson>? settings = null,
        Action<IServiceCollection>? services = null) =>
        new(
            clock: clock,
            database: database,
            settings: settings ?? Operators,
            host: services is null ? null : host => host.ConfigureServices(services));

    /// <summary>Stands for what says where the calls to the models are paused: it says what the test says.</summary>
    private sealed class StandInPauses : ICallPauses
    {
        public IReadOnlyList<CallPause> Said { get; init; } = [];

        public IReadOnlyList<CallPause> Now() => Said;
    }

    /// <summary>Stands for the watch on whether the exchange answers: it says what the test says.</summary>
    private sealed class StandInAnswers : IExchangeOutages
    {
        public IReadOnlyList<ExchangeAnswers> Said { get; init; } = [];

        public IReadOnlyList<ExchangeAnswers> Answers() => Said;

        public bool EntriesPaused(Market market, TradingMode mode) =>
            Said.Any(answers => answers.Market == market && answers.Environment == mode && answers.EntriesPaused);
    }

    /// <summary>Stands for what measures the response times of the screens: it says what the test says.</summary>
    private sealed class StandInScreenTimes : IScreenTimes
    {
        public required ScreenTimesReading Said { get; init; }

        public ScreenTimesReading Read() => Said;
    }

    /// <summary>Stands for what says the cycles of the close that is under way: it says what the test says.</summary>
    private sealed class StandInLoad : ICycleLoad
    {
        public CycleLoad? Said { get; init; }

        public CycleLoad? Now() => Said;
    }

    /// <summary>Stands for what says which agents run cycles: it has none to hand over, and says how many the test says.</summary>
    private sealed class StandInAgents : IRunningAgents
    {
        public int Count { get; init; }

        public Task<IReadOnlyList<RunningAgent>> OfTimeframesAsync(IReadOnlyCollection<Timeframe> timeframes, CancellationToken cancellationToken) =>
            Task.FromResult<IReadOnlyList<RunningAgent>>([]);

        public Task<RunningAgent?> FindAsync(Guid agentId, CancellationToken cancellationToken) => Task.FromResult<RunningAgent?>(null);

        public Task<int> CountAsync(CancellationToken cancellationToken) => Task.FromResult(Count);
    }

    /// <summary>Stands for what counts the calls of the roles: it says what the test says.</summary>
    private sealed class StandInRates : IRoleCallRates
    {
        public required RoleCallRate Said { get; init; }

        public Task<RoleCallRate> RecentAsync(CancellationToken cancellationToken) => Task.FromResult(Said);
    }

    /// <summary>Stands for the limiter of the gateway: it says what the test says, and has room for every read.</summary>
    private sealed class StandInLimits : IExchangeLimits
    {
        public IReadOnlyList<ExchangeLimitUsage> Said { get; init; } = [];

        public IReadOnlyList<ExchangeLimitUsage> Usage() => Said;

        public bool HasRoom(Market market, TradingMode environment) => true;
    }

    /// <summary>Stands for the readings of the clocks of the exchange: it says what the test says.</summary>
    private sealed class StandInClock : IExchangeClock
    {
        public IReadOnlyList<ExchangeClockDrift> Said { get; init; } = [];

        public IReadOnlyList<ExchangeClockDrift> Drift() => Said;

        public bool EntriesPaused(Market market, TradingMode mode) =>
            Said.Any(clock => clock.Market == market && clock.Environment == mode && clock.EntriesPaused);
    }

    private static SettingsJson Operators(SettingsJson file) => file.WithJson("Application:Operators", $"[ \"{Olive}\" ]");

    /// <summary>A browser that is signed in as the operator of the configuration file.</summary>
    private static async Task<HttpClient> OperatorAsync(AccountsApplication application)
    {
        await application.RegisterVerifiedAsync(Olive);

        var client = application.CreateClient();
        await client.SignInAsync(Olive);

        return client;
    }

    private static AngleSharp.Html.Dom.IHtmlDocument Parsed(string page) => new HtmlParser().ParseDocument(page);

    /// <summary>The part of the screen under a heading, by the id of the heading.</summary>
    private static AngleSharp.Dom.IElement PartOf(string page, string headingId) =>
        Parsed(page).GetElementById(headingId)?.ParentElement ?? throw new Xunit.Sdk.XunitException($"The screen has no part {headingId}.");

    /// <summary>What the paragraphs of a part say.</summary>
    private static IReadOnlyList<string> SaidIn(string page, string headingId) =>
        [.. PartOf(page, headingId).QuerySelectorAll("p").Select(said => said.TextContent.Trim())];

    /// <summary>The headings of the columns of the table of a part.</summary>
    private static IReadOnlyList<string> ColumnsOf(string page, string headingId) =>
        [.. PartOf(page, headingId).QuerySelectorAll("thead th").Select(heading => heading.TextContent.Trim())];

    /// <summary>The rows of the table of a part, each as what its cells say. Empty when the part has no table.</summary>
    private static IReadOnlyList<IReadOnlyList<string>> RowsOf(string page, string headingId) =>
    [
        .. PartOf(page, headingId).QuerySelectorAll("tbody tr")
            .Select(row => (IReadOnlyList<string>)[.. row.Children.Select(Said)]),
    ];

    /// <summary>The tile with a label: its figure, what stands under it, and the tile itself.</summary>
    private static (string Figure, string Under, AngleSharp.Dom.IElement Tile) TileOf(string page, string label)
    {
        var tile = Assert.Single(Parsed(page).QuerySelectorAll("main .tiles .tile"), candidate => candidate.QuerySelector(".mut")?.TextContent.Trim() == label);

        return (
            Said(tile.QuerySelector(".tv2") ?? throw new Xunit.Sdk.XunitException($"The tile {label} has no figure.")),
            Said(tile.QuerySelector(".fine") ?? throw new Xunit.Sdk.XunitException($"The tile {label} says nothing under its figure.")),
            tile);
    }

    /// <summary>
    /// What an element says, as a screen reader reads it: the texts of its parts in their
    /// order, one space between two, without the marks that are hidden from a screen reader.
    /// </summary>
    private static string Said(AngleSharp.Dom.IElement element) =>
        string.Join(
            ' ',
            element.Descendants<AngleSharp.Dom.IText>()
                .Where(text => text.ParentElement?.Closest("[aria-hidden='true']") is null)
                .SelectMany(text => text.Data.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries)));
}
