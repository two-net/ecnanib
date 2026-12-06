using System.Globalization;
using Ecnanib.Catalog;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Availability;
using Ecnanib.Platform.BackgroundWork;
using Ecnanib.Platform.Performance;
using Ecnanib.Platform.Persistence;
using Ecnanib.Platform.Settings;

namespace Ecnanib.WebUi.Pages.Operator;

/// <summary>
/// The texts of what the operator status screen shows, in one place (NFR-USA-4): the health of
/// the scheduler, the depth of the queue of the cycles, the last catalog sync of each provider,
/// the use of the request limits of Binance, the drift of the clock, the sizes of the tables,
/// and the rates of errors (FR-OPS-2), and with them where the calls to the AI providers are
/// paused and where Binance is out (NFR-REL-4), how available the service was (NFR-REL-1), and
/// how long its screens took to answer (NFR-PRF-1). Before them the screen says whether the
/// global halt is on (FR-OPS-3), and the readings that matter first, each as a tile. What
/// frames the screen, and the pages that it leads to, have their texts in
/// <see cref="OperatorPages"/>.
/// </summary>
/// <remarks>
/// A state is said as words, and never as a colour alone. What is not known is said as not
/// known, and never as nothing or as a number. Every time is written by the times of its page.
/// </remarks>
public static class OperatorStatusPages
{
    /// <summary>The id of the switch of the global halt, which its label names.</summary>
    public const string HaltSwitchId = "o-halt";

    /// <summary>The id of the heading of the global halt, which names its switch.</summary>
    public const string HaltHeadingId = "o-halt-h";

    /// <summary>The id of the word that says whether the global halt is on, which names its switch with the heading.</summary>
    public const string HaltStateId = "o-halt-t";

    /// <summary>The id of what the global halt does, which describes its switch.</summary>
    public const string HaltExplainedId = "o-halt-x";

    /// <summary>What names the switch of the global halt: its heading, and the word of its state.</summary>
    public const string HaltNamedBy = HaltHeadingId + " " + HaltStateId;

    /// <summary>The id of the heading of the availability, which names its table.</summary>
    public const string AvailabilityId = "status-availability";

    /// <summary>The id of the heading of the response times of the screens, which names its table.</summary>
    public const string ScreensId = "status-screens";

    /// <summary>The id of the heading of the scheduler, which names its table.</summary>
    public const string SchedulerId = "status-scheduler";

    /// <summary>The id of the heading of the queue of the cycles.</summary>
    public const string QueueId = "status-queue";

    /// <summary>The id of the heading of the catalog syncs.</summary>
    public const string CatalogId = "status-catalog";

    /// <summary>The id of the heading of the calls to the AI providers.</summary>
    public const string CallsId = "status-ai-calls";

    /// <summary>The id of the heading of the request limits.</summary>
    public const string LimitsId = "status-limits";

    /// <summary>The id of the heading of the clock.</summary>
    public const string ClockId = "status-clock";

    /// <summary>The id of the heading of the outages of Binance.</summary>
    public const string OutagesId = "status-outages";

    /// <summary>The id of the heading of the tables.</summary>
    public const string TablesId = "status-tables";

    /// <summary>The id of the heading of the errors and warnings.</summary>
    public const string ProblemsId = "status-problems";

    /// <summary>When the screen was written: it follows nothing, so it says of when it is.</summary>
    public static string AsItStood(DateTimeOffset now, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return $"This is how the service stood on {times.AtSecond(now)}. Load the page again for how it stands now.";
    }

    /// <summary>Which of the readings are of one instance alone.</summary>
    public static string OfThisInstance =>
        "The response times of the screens, the queue of the cycles, the pauses of the calls to the AI providers, the request " +
        "limits, the clock, the outages of Binance, and the counts of errors are kept in memory by the instance that answered " +
        "this page. The rest is read from the database.";

    /// <summary>What is written in place of something that is not known.</summary>
    public static string NotKnown => "Not known";

    /// <summary>What is written in place of something that there is none of.</summary>
    public static string None => "None";

    /// <summary>A count, with its thousands apart.</summary>
    public static string Count(long count) => count.ToString("N0", CultureInfo.InvariantCulture);

    /// <summary>What the global halt does, and that a switch of it is recorded, beside its switch.</summary>
    public static string HaltExplained =>
        "While it is on, no agent opens a new position. Open positions stay managed and protected. " +
        "Every change is recorded in the audit trail.";

    /// <summary>Whether the global halt is on, as the word beside its switch.</summary>
    public static string HaltState(bool on) => on ? "On" : "Off";

    /// <summary>
    /// The text of the link to the page that switches the global halt, for a browser that runs
    /// no script: where scripts run, the switch opens that page itself.
    /// </summary>
    public static string ChangeHalt => "Change the global halt";

    /// <summary>
    /// Whether the scheduler is healthy, as its tile says it: no job is overdue, and the latest
    /// run of no job of this version failed.
    /// </summary>
    public static bool IsHealthy(IReadOnlyList<BackgroundJobStatus> jobs)
    {
        ArgumentNullException.ThrowIfNull(jobs);

        return Overdue(jobs) == 0 && Failed(jobs) == 0;
    }

    /// <summary>The health of the scheduler in a few words, on its tile: that it is healthy, or what is wrong.</summary>
    public static string SchedulerState(IReadOnlyList<BackgroundJobStatus> jobs)
    {
        ArgumentNullException.ThrowIfNull(jobs);

        return (Overdue(jobs), Failed(jobs)) switch
        {
            (0, 0) => "Healthy",
            (1, 0) => "1 job overdue",
            (var overdue, 0) => $"{Count(overdue)} jobs overdue",
            (0, 1) => "1 job failed",
            (0, var failed) => $"{Count(failed)} jobs failed",
            var (overdue, failed) => $"{Count(overdue)} overdue, {Count(failed)} failed",
        };
    }

    /// <summary>Where the scheduler runs, under its health.</summary>
    public static string SchedulerInOneProcess => "Candle closes and cycles run in one process";

    /// <summary>The label of the tile of the cycles that run now.</summary>
    public static string CyclesTile => "Cycles in progress";

    /// <summary>
    /// Under the cycles that run: how many agents run cycles, of every user, and how many cycles
    /// of the close that is under way still wait for their candles or for a place.
    /// </summary>
    /// <param name="agents">The agents that run cycles now, as a number alone.</param>
    /// <param name="load">The cycles of the close that the instance runs now, or null when it runs none.</param>
    public static string CyclesExplained(int agents, CycleLoad? load)
    {
        var running = agents switch
        {
            0 => "No agent running",
            1 => "1 agent running",
            _ => $"{Count(agents)} agents running",
        };

        return (load?.AwaitingCandles + load?.Queued) switch
        {
            null or 0 => running,
            1 => $"{running}, 1 cycle queued",
            var queued => $"{running}, {Count(queued.Value)} cycles queued",
        };
    }

    /// <summary>The label of the tile of the request limits of Binance.</summary>
    public static string BudgetTile => "Binance request budget";

    /// <summary>
    /// The largest share that the service has used of what it allows itself of a request limit of
    /// Binance, in percent: the limit that is nearest to being used up. Nothing, where no limit is counted.
    /// </summary>
    public static decimal BudgetPercent(IReadOnlyList<ExchangeLimitUsage> limits)
    {
        ArgumentNullException.ThrowIfNull(limits);

        return limits.Where(limit => limit.Allowed > 0).Select(limit => limit.Used * 100m / limit.Allowed).DefaultIfEmpty(0m).Max();
    }

    /// <summary>How much of the request limit that is nearest to being used up is used, on its tile.</summary>
    public static string Budget(IReadOnlyList<ExchangeLimitUsage> limits) =>
        $"{BudgetPercent(limits).ToString("0", CultureInfo.InvariantCulture)}% of the limit";

    /// <summary>Whose the request limits are, under their use.</summary>
    public static string BudgetExplained => "Limits are per IP address, shared by all users";

    /// <summary>The label of the tile of the drift of the clock.</summary>
    public static string DriftTile => "Clock drift";

    /// <summary>
    /// How far the clock of the service is from the clock of Binance that it is furthest from,
    /// whichever way, in whole milliseconds, or that this is not known when no clock was read.
    /// </summary>
    public static string LargestDrift(IReadOnlyList<ExchangeClockDrift> clocks)
    {
        ArgumentNullException.ThrowIfNull(clocks);

        var drifts = clocks.Where(clock => clock.Drift is not null).Select(clock => clock.Drift!.Value.Duration()).ToList();

        return drifts.Count == 0 ? NotKnown : WholeMilliseconds(drifts.Max());
    }

    /// <summary>
    /// How far the clock of the service may be from a clock of Binance, as the configuration
    /// file sets it, under the drift: Binance refuses a signed request whose time is further off.
    /// </summary>
    public static string ToleranceExplained(IReadOnlyList<ExchangeClockDrift> clocks)
    {
        ArgumentNullException.ThrowIfNull(clocks);

        return clocks.Count == 0
            ? "No clock of Binance is read"
            : $"Tolerance {WholeMilliseconds(clocks.Min(clock => clock.Tolerance))} for signed requests";
    }

    /// <summary>The label of the tile of the calls of the roles that failed.</summary>
    public static string RoleCallsTile => "Role calls that failed";

    /// <summary>
    /// The share of the calls of the roles that did not end with a valid result, in percent, or
    /// that there is no share to say, because no call was made.
    /// </summary>
    public static string RoleCallsFailed(RoleCallRate rate)
    {
        ArgumentNullException.ThrowIfNull(rate);

        return rate.FailedPercent is { } percent ? percent.ToString("0.0", CultureInfo.InvariantCulture) + "%" : "n/a";
    }

    /// <summary>Under the share of the calls that failed: how many calls it is of, whose, and over how long.</summary>
    public static string RoleCallsExplained(RoleCallRate rate)
    {
        ArgumentNullException.ThrowIfNull(rate);

        return rate.Calls switch
        {
            0 => $"No role was called in the last {Span(rate.Window)}",
            1 => $"{Count(rate.Failed)} of 1 call of every agent in the last {Span(rate.Window)}",
            _ => $"{Count(rate.Failed)} of {Count(rate.Calls)} calls of every agent in the last {Span(rate.Window)}",
        };
    }

    /// <summary>The jobs that are overdue.</summary>
    private static int Overdue(IReadOnlyList<BackgroundJobStatus> jobs) => jobs.Count(job => job.Overdue);

    /// <summary>The jobs of this version whose latest run failed. A job of an earlier version runs no more, so its last run says nothing of now.</summary>
    private static int Failed(IReadOnlyList<BackgroundJobStatus> jobs) =>
        jobs.Count(job => job is { Schedule: not null, State: BackgroundJobRunState.Failed });

    /// <summary>A short span of time in whole milliseconds, as a tile says it.</summary>
    private static string WholeMilliseconds(TimeSpan span) =>
        $"{Math.Round(span.TotalMilliseconds, MidpointRounding.AwayFromZero).ToString("N0", CultureInfo.InvariantCulture)} ms";

    /// <summary>A span of time that something is counted over, as it follows "the last": in hours where it is whole hours.</summary>
    private static string Span(TimeSpan span) => span switch
    {
        _ when span == TimeSpan.FromHours(1) => "hour",
        _ when span.Ticks % TimeSpan.TicksPerHour == 0 => $"{Count((long)span.TotalHours)} hours",
        _ => Lasting(span),
    };

    /// <summary>The heading of the availability of the service.</summary>
    public static string AvailabilityHeading => "Availability";

    /// <summary>What the availability is the share of, and what it is held to (NFR-REL-1).</summary>
    /// <param name="targetPercent">The target of the configuration file, in percent.</param>
    public static string AvailabilityExplained(decimal targetPercent) =>
        "The share of each month, by the calendar in UTC, that the service was up for, held against a target of " +
        $"{targetPercent.ToString("0.###", CultureInfo.InvariantCulture)}%. The service is up while an instance runs the " +
        "background work and the database answers it, which it says every minute.";

    /// <summary>What counts as down, and what is left out.</summary>
    public static string AvailabilityCounts =>
        "Time that nothing said so for counts as down. Maintenance that was announced in advance is left out, and " +
        "maintenance that was announced late is not. The figures are read from the database.";

    /// <summary>The name of the table of the months.</summary>
    public static string AvailabilityCaption => "The availability of the service by the month";

    /// <summary>The heading of a month.</summary>
    public static string MonthHeading => "Month";

    /// <summary>The heading of the share of a month that the service was up for.</summary>
    public static string AvailableHeading => "Availability";

    /// <summary>The heading of whether that is the target or more.</summary>
    public static string TargetHeading => "Target";

    /// <summary>The heading of how long the service was down for.</summary>
    public static string DownHeading => "Down";

    /// <summary>The heading of how long the maintenance lasted that is left out.</summary>
    public static string MaintenanceHeading => "Maintenance left out";

    /// <summary>The heading of from when to when a month was measured.</summary>
    public static string MeasuredHeading => "Measured";

    /// <summary>A month of the calendar, by its name and its year.</summary>
    public static string Month(DateOnly month) => month.ToString("MMMM yyyy", CultureInfo.InvariantCulture);

    /// <summary>
    /// The share of a month that the service was up for, in percent. It is cut after three
    /// places and never rounded up, so it says no more than was measured. A month that nothing
    /// was measured of is not known.
    /// </summary>
    public static string Available(MonthAvailability month)
    {
        ArgumentNullException.ThrowIfNull(month);

        return month.Percent is { } percent
            ? (Math.Floor(percent * 1000m) / 1000m).ToString("0.###", CultureInfo.InvariantCulture) + "%"
            : NotKnown;
    }

    /// <summary>Whether a month is at its target, in words.</summary>
    public static string Target(MonthAvailability month)
    {
        ArgumentNullException.ThrowIfNull(month);

        return MetOrMissed(month.MeetsTarget);
    }

    /// <summary>Whether something is at its target, in words. What is not known is said as not known.</summary>
    private static string MetOrMissed(bool? meetsTarget) => meetsTarget switch
    {
        true => "Met",
        false => "Missed",
        null => NotKnown,
    };

    /// <summary>How long the service was down for in a month, or that this is not known.</summary>
    public static string Down(MonthAvailability month)
    {
        ArgumentNullException.ThrowIfNull(month);

        return month.Percent is null ? NotKnown : Lasting(month.Down);
    }

    /// <summary>How long the maintenance lasted that is left out of a month, or that this is not known.</summary>
    public static string Maintenance(MonthAvailability month)
    {
        ArgumentNullException.ThrowIfNull(month);

        return month.MeasuredFrom is null ? NotKnown : Lasting(month.Maintenance);
    }

    /// <summary>From when to when a month was measured.</summary>
    public static string Measured(MonthAvailability month, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(month);
        ArgumentNullException.ThrowIfNull(times);

        return month is { MeasuredFrom: { } from, MeasuredUntil: { } until }
            ? $"From {times.At(from)} to {times.At(until)}"
            : "Nothing of it was measured";
    }

    /// <summary>A length of time in days, hours, minutes, and seconds, without the parts that are nothing.</summary>
    public static string Lasting(TimeSpan time)
    {
        if (time < TimeSpan.FromSeconds(1))
        {
            return None;
        }

        string[] parts =
        [
            time.Days > 0 ? Count(time.Days) + " d" : string.Empty,
            time.Hours > 0 ? Count(time.Hours) + " h" : string.Empty,
            time.Minutes > 0 ? Count(time.Minutes) + " min" : string.Empty,
            time.Seconds > 0 ? Count(time.Seconds) + " s" : string.Empty,
        ];

        return string.Join(' ', parts.Where(part => part.Length > 0));
    }

    /// <summary>The heading of the response times of the screens.</summary>
    public static string ScreensHeading => "Response times of the screens";

    /// <summary>What is measured, where, and what it is held to (NFR-PRF-1).</summary>
    public static string ScreensExplained =>
        "How long the server took to answer each screen that it showed, held against a target: " +
        $"{ScreenTarget.Percent} of 100 answers within {Milliseconds(ScreenTarget.Within)}. It is measured at the server, " +
        "from the request to the page that answers it.";

    /// <summary>What counts as a screen that was shown, by whom it is counted, and since when.</summary>
    public static string ScreensCounted(DateTimeOffset since, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return "A page counts when it was asked for and shown, and when it asked for itself again to follow what changed. " +
            "What a form did does not count, and neither does an answer that sent the browser on. This instance measures " +
            $"since it started, on {times.At(since)}.";
    }

    /// <summary>That no screen was shown.</summary>
    public static string NoScreens => "No screen was shown in the last 24 hours.";

    /// <summary>The name of the table of the response times.</summary>
    public static string ScreensCaption => "The response times of each screen";

    /// <summary>The heading of the route of a screen.</summary>
    public static string ScreenHeading => "Screen";

    /// <summary>The heading of how often a screen was shown in the last hour.</summary>
    public static string ShownLastHourHeading => "Shown, last hour";

    /// <summary>The heading of the 95th percentile of the last hour.</summary>
    public static string AnsweredLastHourHeading => $"{ScreenTarget.Percent} of 100 within, last hour";

    /// <summary>The heading of whether the last hour is at the target.</summary>
    public static string TargetLastHourHeading => "Target, last hour";

    /// <summary>The heading of how often a screen was shown in the last 24 hours.</summary>
    public static string ShownLastDayHeading => "Shown, last 24 hours";

    /// <summary>The heading of the 95th percentile of the last 24 hours.</summary>
    public static string AnsweredLastDayHeading => $"{ScreenTarget.Percent} of 100 within, last 24 hours";

    /// <summary>The heading of whether the last 24 hours are at the target.</summary>
    public static string TargetLastDayHeading => "Target, last 24 hours";

    /// <summary>What the row of every screen together is called.</summary>
    public static string AllScreens => "All screens";

    /// <summary>What the row of the screens that are not told apart is called.</summary>
    public static string OtherScreens => "Other screens";

    /// <summary>
    /// The time that 95 of 100 answers were within. Times are counted in steps, so it is the end
    /// of a step: the answers took that long at the most. Not known when nothing was shown.
    /// </summary>
    public static string Answered(AnswerTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return times switch
        {
            { Count: 0 } => NotKnown,
            { BeyondLongest: true } => "More than a minute",
            _ => Milliseconds(times.Percentile),
        };
    }

    /// <summary>Whether the answers of a span of time are at the target, in words.</summary>
    public static string Target(AnswerTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return MetOrMissed(times.MeetsTarget);
    }

    /// <summary>The heading of the health of the scheduler.</summary>
    public static string SchedulerHeading => "Scheduler";

    /// <summary>What the table of the jobs holds, and what makes a job overdue.</summary>
    public static string SchedulerExplained =>
        "Each scheduled job with its latest run, as the database has it. A scheduler that runs starts a job within a second " +
        "of when it is due.";

    /// <summary>The health of the scheduler in one sentence: how many jobs are overdue, and what that says.</summary>
    public static string SchedulerHealth(IReadOnlyList<BackgroundJobStatus> jobs)
    {
        ArgumentNullException.ThrowIfNull(jobs);

        const string means =
            "no instance runs the background work, a run outlasts its schedule, or the work has just started and still settles and reconciles first.";

        return jobs.Count(job => job.Overdue) switch
        {
            0 => "No job is overdue.",
            1 => $"1 job is overdue: {means}",
            var overdue => $"{Count(overdue)} jobs are overdue: {means}",
        };
    }

    /// <summary>The name of the table of the jobs.</summary>
    public static string JobsCaption => "The scheduled jobs";

    /// <summary>The heading of the name of a job.</summary>
    public static string JobHeading => "Job";

    /// <summary>The heading of when a job runs.</summary>
    public static string ScheduleHeading => "Schedule";

    /// <summary>The heading of when the latest run of a job started.</summary>
    public static string StartedHeading => "Latest run started";

    /// <summary>The heading of when that run ended.</summary>
    public static string EndedHeading => "Ended";

    /// <summary>The heading of how that run ended.</summary>
    public static string OutcomeHeading => "How it ended";

    /// <summary>The heading of when the next run of a job is due.</summary>
    public static string DueHeading => "Next run";

    /// <summary>When a job runs, or that this version of the application does not have it.</summary>
    public static string Schedule(BackgroundJobSchedule? schedule) => schedule switch
    {
        null => "Not a job of this version",
        { OnUtcBoundaries: true } => $"{Every(schedule.Period)}, on the UTC clock",
        _ => Every(schedule.Period),
    };

    /// <summary>When the latest run of a job started, or that it has not run yet.</summary>
    public static string Started(BackgroundJobStatus job, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(job);
        ArgumentNullException.ThrowIfNull(times);

        return job.LastStartedAt is { } at ? times.AtSecond(at) : NameOf(BackgroundJobRunState.NoRunYet);
    }

    /// <summary>When the latest run of a job ended, or that no end of it is recorded.</summary>
    public static string Ended(BackgroundJobStatus job, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(job);
        ArgumentNullException.ThrowIfNull(times);

        return job switch
        {
            { LastFinishedAt: { } at } => times.AtSecond(at),
            { State: BackgroundJobRunState.NoRunYet } => None,
            _ => "No end recorded",
        };
    }

    /// <summary>
    /// What the database says of the latest run of a job. A run with no end is still going, or
    /// the process ended before it did: the database cannot tell which, and neither does this.
    /// </summary>
    public static string NameOf(BackgroundJobRunState state) => state switch
    {
        BackgroundJobRunState.NoRunYet => "No run yet",
        BackgroundJobRunState.NotEnded => "Still going, or cut off",
        BackgroundJobRunState.Succeeded => "Succeeded",
        BackgroundJobRunState.Failed => "Failed. The error is in the log.",
        BackgroundJobRunState.Stopped => "Stopped by the application",
        _ => throw new ArgumentOutOfRangeException(nameof(state), state, "The state of a run has no text."),
    };

    /// <summary>When the next run of a job is due, and whether it is overdue.</summary>
    public static string Due(BackgroundJobStatus job, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(job);
        ArgumentNullException.ThrowIfNull(times);

        return job switch
        {
            { Schedule: null } => NotKnown,
            { DueAt: null } => "Due at once",
            { Overdue: true, DueAt: { } at } => $"Overdue since {times.AtSecond(at)}",
            { DueAt: { } at } => times.AtSecond(at),
        };
    }

    /// <summary>The heading of the depth of the queue of the cycles.</summary>
    public static string QueueHeading => "Queue of the cycles";

    /// <summary>What the queue is of.</summary>
    public static string QueueExplained =>
        "The cycles of the candle close that this instance runs now, by how far each has come. A test cycle runs outside the queue.";

    /// <summary>That no close is under way on the instance that answered.</summary>
    public static string NoCloseUnderWay =>
        "No close is under way: the cycles of the last close are over, or this instance stands by.";

    /// <summary>The name of the table of the queue.</summary>
    public static string QueueCaption => "The cycles of the close that is under way";

    /// <summary>The heading of the close that the cycles are of.</summary>
    public static string CloseHeading => "Close";

    /// <summary>The heading of the cycles whose candles the exchange has not given yet.</summary>
    public static string AwaitingCandlesHeading => "Waiting for candles";

    /// <summary>The heading of the cycles that wait for a place with their providers and keys.</summary>
    public static string QueuedHeading => "Waiting for a place";

    /// <summary>The heading of the cycles that run.</summary>
    public static string RunningHeading => "Running";

    /// <summary>The heading of the last catalog sync of each provider.</summary>
    public static string CatalogHeading => "Catalog syncs";

    /// <summary>What the table of the syncs holds.</summary>
    public static string CatalogExplained =>
        "The latest sync of the catalog of each AI provider, and the latest one that succeeded, which is what the catalog holds.";

    /// <summary>The name of the table of the syncs.</summary>
    public static string SyncsCaption => "The latest catalog sync of each provider";

    /// <summary>The heading of which key the catalog of a provider is synced with.</summary>
    public static string SyncedWithHeading => "Synced with";

    /// <summary>The heading of the latest sync of a provider.</summary>
    public static string LatestSyncHeading => "Latest sync";

    /// <summary>The heading of how the latest sync ended.</summary>
    public static string SyncResultHeading => "How it ended";

    /// <summary>The heading of what the latest sync counted.</summary>
    public static string SyncCountsHeading => "Models";

    /// <summary>The heading of the latest sync that succeeded.</summary>
    public static string LatestSucceededHeading => "Latest sync that succeeded";

    /// <summary>
    /// Which key the catalog of a provider is synced with, and so when: the key that the
    /// configuration file holds for it, or the keys of users (FR-CAT-3). It says nothing of a key.
    /// </summary>
    public static string SyncedWith(bool hasCatalogKey) => hasCatalogKey
        ? "The key of the service, on the schedule and on demand"
        : "The keys of users, as each is checked";

    /// <summary>When a sync started and why, or that the provider was never synced.</summary>
    public static string Sync(CatalogSyncRun? run, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        if (run is null)
        {
            return "Not synced yet";
        }

        var why = run.Cause switch
        {
            CatalogSyncCause.Scheduled => "on the schedule",
            CatalogSyncCause.OnDemand => "on demand",
            CatalogSyncCause.KeyValidated => "with the key of a user",
            _ => throw new ArgumentOutOfRangeException(nameof(run), run.Cause, "The cause of a sync has no text."),
        };

        return $"{times.At(run.StartedAt)}, {why}";
    }

    /// <summary>How a sync ended, and of one that failed why, in the word that it was recorded with (FR-CAT-7).</summary>
    public static string Result(CatalogSyncRun? run) => run switch
    {
        null => None,
        { Result: CatalogSyncResult.Succeeded } => "Succeeded",
        { Failure: CatalogSyncFailure.KeyRefused } => "Failed: the provider refused the key",
        { Failure: CatalogSyncFailure.TimedOut } => "Failed: the provider took too long",
        { Failure: CatalogSyncFailure.NoList } => "Failed: the provider gave no list of its models",
        { Failure: CatalogSyncFailure.Error } => "Failed: the list could not be stored. The error is in the log.",
        _ => "Failed",
    };

    /// <summary>How many models a sync added, changed, and marked unavailable.</summary>
    public static string SyncCounts(CatalogSyncRun? run) => run is null
        ? None
        : $"{Count(run.Added)} added, {Count(run.Changed)} changed, {Count(run.Unavailable)} marked unavailable";

    /// <summary>When the latest sync that succeeded started, or that none did.</summary>
    public static string Succeeded(CatalogSyncRun? run, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return run is null ? "None yet" : times.At(run.StartedAt);
    }

    /// <summary>The heading of the last catalog sync of each provider on the operator status screen.</summary>
    public static string CatalogSyncHeading => "Catalog sync";

    /// <summary>The text of the link that leads from the catalog syncs to the model catalog.</summary>
    public static string OpenCatalog => "Open the catalog";

    /// <summary>The heading of what the latest sync of a provider came to.</summary>
    public static string LastResultHeading => "Last result";

    /// <summary>The heading of how many models of a provider the catalog holds that the provider still offers.</summary>
    public static string ModelsHeading => "Models";

    /// <summary>
    /// What the latest sync of a provider came to, in a sentence: what it changed in the catalog,
    /// or why it failed, in the word that it was recorded with, and that the catalog is as it was
    /// (FR-CAT-7). A provider that was never synced has no run.
    /// </summary>
    public static string LastResult(CatalogSyncRun? run) => run switch
    {
        null => "No run yet",
        { Result: CatalogSyncResult.Succeeded } => Changes(run),
        { Failure: CatalogSyncFailure.KeyRefused } => $"Sync failed: the provider refused the key. {CatalogKept}",
        { Failure: CatalogSyncFailure.TimedOut } => $"Sync failed: the provider did not respond. {CatalogKept}",
        { Failure: CatalogSyncFailure.NoList } => $"Sync failed: the provider gave no list of its models. {CatalogKept}",
        { Failure: CatalogSyncFailure.Error } => $"Sync failed: the list could not be stored. The error is in the log. {CatalogKept}",
        _ => $"Sync failed. {CatalogKept}",
    };

    /// <summary>Whether the latest sync of a provider failed, which its result is marked for as well as said.</summary>
    public static bool HasFailed(CatalogSyncRun? run) => run is { Result: not CatalogSyncResult.Succeeded };

    /// <summary>
    /// Under the result of the latest sync of a provider: when that sync started and why, and
    /// after one that failed, which sync the catalog still holds. Nothing for a provider that
    /// was never synced.
    /// </summary>
    public static string SyncedWhen(ProviderSyncStatus sync, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(sync);
        ArgumentNullException.ThrowIfNull(times);

        return sync switch
        {
            { Latest: null } => string.Empty,
            { Latest: { Result: CatalogSyncResult.Succeeded } latest } => Sync(latest, times),
            { Latest: { } latest, LatestSucceeded: { } succeeded } =>
                $"{Sync(latest, times)}. The catalog holds the sync of {times.At(succeeded.StartedAt)}.",
            { Latest: { } latest } => $"{Sync(latest, times)}. No sync has succeeded yet.",
        };
    }

    /// <summary>What a sync that failed left of the catalog.</summary>
    private static string CatalogKept => "The existing catalog was kept.";

    /// <summary>What a sync that succeeded changed in the catalog of its provider, or that it changed nothing.</summary>
    private static string Changes(CatalogSyncRun run)
    {
        string[] parts =
        [
            run.Added switch { 0 => string.Empty, 1 => "1 model added", var added => $"{Count(added)} models added" },
            run.Changed switch { 0 => string.Empty, 1 => "1 model changed", var changed => $"{Count(changed)} models changed" },
            run.Unavailable switch { 0 => string.Empty, 1 => "1 model became unavailable", var gone => $"{Count(gone)} models became unavailable" },
        ];

        return parts.Any(part => part.Length > 0) ? string.Join(", ", parts.Where(part => part.Length > 0)) : "No changes";
    }

    /// <summary>The heading of the calls to the AI providers.</summary>
    public static string CallsHeading => "Calls to the AI providers";

    /// <summary>What the table of the calls holds, and what a pause is.</summary>
    public static string CallsExplained =>
        "Whether the calls to the models of each provider are made. After failures in a row the calls to a provider, of all " +
        "users, are paused for a while and then made again, and so are the calls with one key that a provider keeps refusing. " +
        "A key is counted, and is shown nowhere.";

    /// <summary>The name of the table of the calls.</summary>
    public static string CallsCaption => "The calls to each AI provider";

    /// <summary>The heading of an AI provider.</summary>
    public static string CallProviderHeading => "Provider";

    /// <summary>The heading of whether the calls to a provider are made.</summary>
    public static string CallStateHeading => "Calls";

    /// <summary>The heading of the calls in a row that a provider left without an answer.</summary>
    public static string CallFailuresHeading => "Failures in a row";

    /// <summary>The heading of the pauses in a row of the calls to a provider.</summary>
    public static string CallTripsHeading => "Pauses in a row";

    /// <summary>The heading of the keys that a provider keeps refusing.</summary>
    public static string KeysInTroubleHeading => "Keys that it refuses";

    /// <summary>The heading of the keys that no call is made with now.</summary>
    public static string KeysPausedHeading => "Of them paused now";

    /// <summary>Whether the calls to a provider are made, and until when they are not (NFR-REL-4).</summary>
    public static string NameOf(CallPause pause, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(pause);
        ArgumentNullException.ThrowIfNull(times);

        return pause switch
        {
            { PausedUntil: { } until } => $"Paused until {times.AtSecond(until)}: the provider left calls without an answer",
            { Trips: > 0 } => "Made again after a pause: the next failure pauses them again",
            _ => "Made",
        };
    }

    /// <summary>The heading of the use of the request limits of Binance.</summary>
    public static string LimitsHeading => "Request limits of Binance";

    /// <summary>What the table of the limits holds, and whose the limits are.</summary>
    public static string LimitsExplained =>
        "The request weight that the service used of each limit in the last minute, as its own limiter counts it. Binance " +
        "counts each limit against the address of the service, for all users together.";

    /// <summary>The name of the table of the limits.</summary>
    public static string LimitsCaption => "The use of each request limit";

    /// <summary>The heading of what a limit is on.</summary>
    public static string LimitHeading => "Limit";

    /// <summary>The heading of the environment of a limit or of a clock: the real exchange, or the test environment.</summary>
    public static string EnvironmentHeading => "Environment";

    /// <summary>The heading of the request weight that the service used.</summary>
    public static string UsedHeading => "Used";

    /// <summary>The heading of the part of a limit that the service allows itself.</summary>
    public static string AllowedHeading => "Allowed to the service";

    /// <summary>The heading of what Binance allows the address of the service.</summary>
    public static string LimitOfBinanceHeading => "Limit of Binance";

    /// <summary>The heading of what Binance itself last said that it counted.</summary>
    public static string ReportedHeading => "Counted by Binance";

    /// <summary>The heading of the calls that wait for their turn.</summary>
    public static string WaitingHeading => "Calls waiting";

    /// <summary>The heading of whether calls are held back because Binance signalled too many.</summary>
    public static string HeldHeading => "Held back";

    /// <summary>The request weight that was used, and how much that is of what the service allows itself.</summary>
    public static string Used(ExchangeLimitUsage usage)
    {
        ArgumentNullException.ThrowIfNull(usage);

        return usage.Allowed > 0
            ? $"{Count(usage.Used)}, which is {(usage.Used * 100m / usage.Allowed).ToString("0.#", CultureInfo.InvariantCulture)} percent of what is allowed"
            : Count(usage.Used);
    }

    /// <summary>What Binance last said that it had counted, and when, or that it has not said.</summary>
    public static string Reported(ExchangeLimitUsage usage, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(usage);
        ArgumentNullException.ThrowIfNull(times);

        return usage switch
        {
            { Reported: null } => "Not said yet",
            { Reported: { } weight, ReportedAt: { } at } => $"{Count(weight)}, on {times.AtSecond(at)}",
            { Reported: { } weight } => Count(weight),
        };
    }

    /// <summary>Until when no call is sent, because Binance signalled that it has had too many, or that calls are sent.</summary>
    public static string Held(ExchangeLimitUsage usage, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(usage);
        ArgumentNullException.ThrowIfNull(times);

        return usage.HeldUntil is { } until ? $"Until {times.AtSecond(until)}: Binance signalled too many requests" : "No";
    }

    /// <summary>The heading of the drift of the clock.</summary>
    public static string ClockHeading => "Clock";

    /// <summary>What the table of the clocks holds, and what follows from a clock that is off.</summary>
    public static string ClockExplained =>
        "How far the clock of the service is from each clock of Binance. New entries are paused on a market while its clock " +
        "is not within the tolerance.";

    /// <summary>The name of the table of the clocks.</summary>
    public static string ClocksCaption => "The clock of the service against each clock of Binance";

    /// <summary>The heading of the market of a clock.</summary>
    public static string MarketHeading => "Market";

    /// <summary>The heading of how a clock stands.</summary>
    public static string ClockStateHeading => "State";

    /// <summary>The heading of how far the clock of the service is from a clock of Binance.</summary>
    public static string DriftHeading => "Drift";

    /// <summary>The heading of how long Binance took to answer a reading.</summary>
    public static string RoundTripHeading => "Round trip";

    /// <summary>The heading of when a clock was last read.</summary>
    public static string ReadHeading => "Read";

    /// <summary>The heading of how far the clock of the service may be from a clock of Binance.</summary>
    public static string ToleranceHeading => "Tolerance";

    /// <summary>How the clock of the service stands against a clock of Binance, and what follows from it (FR-BIN-5).</summary>
    public static string NameOf(ExchangeClockState state) => state switch
    {
        ExchangeClockState.Unknown => "Not read: new entries are paused",
        ExchangeClockState.Within => "Within the tolerance",
        ExchangeClockState.Exceeded => "Beyond the tolerance: new entries are paused",
        ExchangeClockState.Refused => "Binance refused a call for its time: new entries are paused",
        _ => throw new ArgumentOutOfRangeException(nameof(state), state, "The state of a clock has no text."),
    };

    /// <summary>How far the clock of the service was from a clock of Binance at the latest reading, and which way.</summary>
    public static string Drift(TimeSpan? drift) => drift switch
    {
        null => NotKnown,
        { } ahead when ahead > TimeSpan.Zero => $"{Milliseconds(ahead)} ahead of Binance",
        { } behind when behind < TimeSpan.Zero => $"{Milliseconds(behind.Negate())} behind Binance",
        _ => None,
    };

    /// <summary>A short span of time, in milliseconds, or that it is not known.</summary>
    public static string Milliseconds(TimeSpan? span)
    {
        if (span is not { } known)
        {
            return NotKnown;
        }

        var milliseconds = Math.Round(known.TotalMilliseconds, 1);

        return milliseconds == 1 ? "1 millisecond" : $"{milliseconds.ToString("0.#", CultureInfo.InvariantCulture)} milliseconds";
    }

    /// <summary>When a clock was last read, or that it has not been read.</summary>
    public static string Read(DateTimeOffset? at, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return at is { } read ? times.AtSecond(read) : "Not read yet";
    }

    /// <summary>The heading of the outages of Binance.</summary>
    public static string OutagesHeading => "Outages of Binance";

    /// <summary>What the table of the outages holds, and what follows from an outage.</summary>
    public static string OutagesExplained =>
        "Whether Binance answers the calls of the service on each market. While it is out on a market, new entries are " +
        "paused there, and the users whose agents run there are told. Every other call goes on being made: what is open " +
        "is protected and closed whenever Binance takes it.";

    /// <summary>The name of the table of the outages.</summary>
    public static string OutagesCaption => "Whether Binance answers on each market";

    /// <summary>The heading of whether Binance answers.</summary>
    public static string AnswersHeading => "State";

    /// <summary>The heading of the calls in a row that Binance left without an answer.</summary>
    public static string UnansweredHeading => "Calls in a row without an answer";

    /// <summary>The heading of when Binance last answered a call.</summary>
    public static string AnsweredHeading => "Last answered";

    /// <summary>Whether Binance answers on a market, and since when it does not, with what follows (NFR-REL-4).</summary>
    public static string NameOf(ExchangeAnswers answers, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(answers);
        ArgumentNullException.ThrowIfNull(times);

        return answers.OutageSince is { } since ? $"Out since {times.AtSecond(since)}: new entries are paused" : "Answers";
    }

    /// <summary>When Binance last answered a call on a market, or that it has answered none since the start.</summary>
    public static string Answered(DateTimeOffset? at, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return at is { } answered ? times.AtSecond(answered) : "Not since the start";
    }

    /// <summary>The heading of the sizes of the tables.</summary>
    public static string TablesHeading => "Table sizes";

    /// <summary>That the tables are whole, beside their heading: none is split into partitions (NFR-DAT-4).</summary>
    public static string NotPartitioned => "No table is partitioned";

    /// <summary>
    /// What the table of the sizes holds: that the rows are an estimate and no count, and what
    /// the retention of a table says.
    /// </summary>
    public static string TablesExplained =>
        "What each table of the database takes on disk, with its indexes, the largest first. The rows are what the database " +
        "estimates, and no count. The retention is how long the scheduled jobs keep a row: a table that is kept is cleared by none of them.";

    /// <summary>What the tables take together.</summary>
    public static string TotalSize(IReadOnlyList<TableSize> tables)
    {
        ArgumentNullException.ThrowIfNull(tables);

        return $"The {Count(tables.Count)} tables take {Size(tables.Sum(table => table.Bytes))} together.";
    }

    /// <summary>The name of the table of the sizes.</summary>
    public static string TablesCaption => "The size of each table";

    /// <summary>The heading of the name of a table of the database.</summary>
    public static string TableHeading => "Table";

    /// <summary>The heading of what a table takes on disk.</summary>
    public static string SizeHeading => "Size";

    /// <summary>The heading of how many rows the database estimates that a table holds.</summary>
    public static string RowsHeading => "Rows";

    /// <summary>The heading of how long the rows of a table are kept.</summary>
    public static string RetentionHeading => "Retention";

    /// <summary>How many rows the database estimates that a table holds, or that no estimate was read.</summary>
    public static string Rows(long? rows) => rows is { } estimated ? Count(estimated) : NotKnown;

    /// <summary>
    /// How long the rows of a table are kept, by the table as the database names it (NFR-DAT-5):
    /// the days of the configuration file for what a role answered, the record of a cycle with
    /// what hangs on it, a notification, and an event of the audit trail, and one row of a day
    /// for the equity over time. No job deletes from any other table. See docs/retention.md.
    /// </summary>
    /// <param name="table">The table, as the database names it.</param>
    /// <param name="kept">How many days each kind of record is kept, as the configuration file says.</param>
    public static string Retention(string table, RetentionSettings kept)
    {
        ArgumentNullException.ThrowIfNull(kept);

        return table switch
        {
            // A call of a role goes with its cycle when the cycles are kept for fewer days than the calls.
            "role_outputs" => Days(Math.Min(kept.TranscriptDays, kept.DecisionDays)),
            "decision_cycles" or "risk_checks" or "risk_check_rules" or "analyst_calls" or "shadow_trades" => Days(kept.DecisionDays),
            "notifications" => Days(kept.NotificationDays),
            "audit_events" => Days(kept.AuditDays),
            "equity_snapshots" => $"One a day after {Days(EquityThinning.AfterDays)}",
            _ => "Kept",
        };

        static string Days(int days) => days == 1 ? "1 day" : $"{Count(days)} days";
    }

    /// <summary>A size on disk, in the largest unit that it is at least one of. A unit is 1,024 of the one below it.</summary>
    public static string Size(long bytes)
    {
        const double kilobyte = 1024;
        const double megabyte = kilobyte * 1024;
        const double gigabyte = megabyte * 1024;

        return bytes switch
        {
            1 => "1 byte",
            < (long)kilobyte => $"{Count(bytes)} bytes",
            < (long)megabyte => $"{In(bytes / kilobyte)} kB",
            < (long)gigabyte => $"{In(bytes / megabyte)} MB",
            _ => $"{In(bytes / gigabyte)} GB",
        };

        static string In(double units) => units.ToString("#,0.#", CultureInfo.InvariantCulture);
    }

    /// <summary>The heading of the rates of errors.</summary>
    public static string ProblemsHeading => "Errors and warnings";

    /// <summary>What is counted, by whom, and since when.</summary>
    public static string ProblemsExplained(DateTimeOffset since, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return "The errors and warnings that this instance logged, by the area of the application that logged them. It counts " +
            $"since it started, on {times.At(since)}. What went wrong is in the log.";
    }

    /// <summary>That nothing was counted.</summary>
    public static string NoProblems => "No error and no warning was logged in the last 24 hours.";

    /// <summary>The name of the table of the counts.</summary>
    public static string ProblemsCaption => "The errors and warnings of each area";

    /// <summary>The heading of the area that logged.</summary>
    public static string AreaHeading => "Area";

    /// <summary>The heading of the errors of the last hour.</summary>
    public static string ErrorsLastHourHeading => "Errors, last hour";

    /// <summary>The heading of the warnings of the last hour.</summary>
    public static string WarningsLastHourHeading => "Warnings, last hour";

    /// <summary>The heading of the errors of the last 24 hours.</summary>
    public static string ErrorsLastDayHeading => "Errors, last 24 hours";

    /// <summary>The heading of the warnings of the last 24 hours.</summary>
    public static string WarningsLastDayHeading => "Warnings, last 24 hours";

    /// <summary>What was logged outside the application's own code: by the framework and the libraries.</summary>
    public static string OutsideTheApplication => "Outside the application";

    /// <summary>How often a job runs, in the largest unit that its period is whole in.</summary>
    private static string Every(TimeSpan period)
    {
        var (amount, unit) = period switch
        {
            _ when period.Ticks % TimeSpan.TicksPerDay == 0 => (period.TotalDays, "day"),
            _ when period.Ticks % TimeSpan.TicksPerHour == 0 => (period.TotalHours, "hour"),
            _ when period.Ticks % TimeSpan.TicksPerMinute == 0 => (period.TotalMinutes, "minute"),
            _ => (period.TotalSeconds, "second"),
        };

        return amount == 1 ? $"Every {unit}" : $"Every {amount.ToString("0.###", CultureInfo.InvariantCulture)} {unit}s";
    }
}
