using System.Collections.Concurrent;
using Ecnanib.Platform.LiveUpdates;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;

namespace Ecnanib.DecisionEngine;

/// <summary>
/// The cycles that run now, each with how far it has come, what each role of its team does, and
/// what it has found so far: cycle progress updates in the UI without a manual refresh
/// (FR-NTF-2), and the agent screen shows the team at work (FR-ANI-1). A cycle is recorded once,
/// when it ends, so what it does until then is said here, and nowhere else. See "The progress
/// of a cycle" in docs/cycles.md.
/// </summary>
/// <remarks>
/// <para>
/// It is asked for the user that a page hands over, which is the one of its connection: the
/// Decision Engine may not use Accounts. The cycle of an agent of another user is not found.
/// </para>
/// <para>
/// It answers from memory, at once, for this process: the cycles that this instance runs. A
/// cycle that a candle close started runs on the one instance that runs the background work.
/// Nothing of it is stored: the record of the cycle has all of it, when the cycle has ended.
/// </para>
/// <para>
/// <b>It holds what each role gave as a valid result,</b> from the moment that the role gave
/// it, and what became of the plan: what the team decided, what each check of the Risk Guard
/// made of what goes on, and how the cycle ended. See <see cref="CycleFindings"/>. An answer
/// that was rejected is not among it: a cycle says that the call was made and how it ended, and
/// the record of the cycle has the answer. The results are those that the cycle goes on with,
/// and nothing reads one from here to decide anything.
/// </para>
/// <para>
/// A cycle that has ended is kept for a moment, <see cref="RunningCycle.KeptAfterEnd"/>, with
/// how each role ended, what it found, and its outcome, so that a page shows that before its
/// team is at rest again: without it, what the last role gave would be gone as it is said.
/// </para>
/// </remarks>
public interface ICycleProgress
{
    /// <summary>
    /// The cycles of an agent of a user that run now, and those that ended a moment ago, in the
    /// order that they started in.
    /// </summary>
    /// <param name="userId">The user whose agent it is.</param>
    /// <param name="agentId">The agent.</param>
    IReadOnlyList<RunningCycle> OfAgent(Guid userId, Guid agentId);
}

/// <summary>
/// A cycle that runs, with the steps that it has come to so far, what each role of its team
/// does, and what it has found, or one that ended a moment ago, with how each role ended and
/// how the cycle did.
/// </summary>
/// <param name="CycleId">The id of the cycle, which its record will have.</param>
/// <param name="Kind">What started it: the close of a candle, or its user, as a test.</param>
/// <param name="ClosedAt">The close of the candle that it is for.</param>
/// <param name="StartedAt">When it started.</param>
/// <param name="Steps">The steps that it has come to, in their order. The last of them is what it does now.</param>
/// <param name="Roles">The four roles of its team, in the order of <see cref="Role"/>, each with what it does now.</param>
/// <param name="EndedAt">When it ended, or null while it runs.</param>
/// <param name="Findings">
/// What the cycle has found so far: the valid result of each role, what goes on of the plan, and
/// what the Risk Guard made of it. It is what <see cref="CycleFindings.Of"/> reads from the
/// record of the cycle once that is stored. Null where whatever says the cycle keeps none.
/// </param>
/// <param name="Outcome">
/// What the team decided, from the moment that it has, and how the cycle ended, once it has
/// ended: what its record says. Null until then: a cycle that runs and says none has not decided
/// yet. A cycle that an error or a stop ends while the Risk Guard checks what goes on ends as
/// its record says, which is another outcome than the decision that it said before.
/// </param>
public sealed record RunningCycle(
    Guid CycleId,
    CycleKind Kind,
    DateTimeOffset ClosedAt,
    DateTimeOffset StartedAt,
    IReadOnlyList<ReachedStep> Steps,
    IReadOnlyList<RoleProgress> Roles,
    DateTimeOffset? EndedAt = null,
    CycleFindings? Findings = null,
    CycleOutcome? Outcome = null)
{
    /// <summary>
    /// How long a cycle that has ended is kept, so that a page shows how each role ended
    /// before its team is at rest again.
    /// </summary>
    public static readonly TimeSpan KeptAfterEnd = TimeSpan.FromSeconds(5);

    /// <summary>Whether the cycle ended so long ago that it is kept no longer.</summary>
    /// <param name="now">The time that it is.</param>
    public bool IsGoneAt(DateTimeOffset now) => EndedAt is { } endedAt && endedAt + KeptAfterEnd <= now;
}

/// <summary>A step that a cycle came to.</summary>
/// <param name="Step">The step.</param>
/// <param name="At">When the cycle came to it.</param>
public sealed record ReachedStep(CycleStep Step, DateTimeOffset At);

/// <summary>A role of the team of a cycle, with what it does now and what became of its calls so far.</summary>
/// <param name="Role">The role.</param>
/// <param name="State">What it does now.</param>
/// <param name="Attempts">
/// How many calls of the role are over in the cycle: none while its first is under way, and two
/// at the most (FR-TEAM-9). A role that works on after a call that timed out, or whose answer
/// was not valid, is being called once more. A call is said as it is over, a moment before its
/// role is: a role that works with a valid call over is done with the next signal.
/// </param>
/// <param name="LastOutcome">How the last of those calls ended, or null while none is over.</param>
/// <param name="LastValidation">
/// What the validation made of the answer of that call, or null while none is over. A call that
/// succeeded gave an answer, and this says whether the answer was valid: a role whose answer was
/// rejected is called once more, as one whose call timed out is.
/// </param>
public sealed record RoleProgress(
    Role Role,
    RoleState State,
    int Attempts = 0,
    RoleCallOutcome? LastOutcome = null,
    RoleValidation? LastValidation = null);

/// <summary>
/// What a role of a team does in a cycle (FR-ANI-1). A role moves from waiting to working when
/// the cycle comes to its step, and from there to done or to failed.
/// </summary>
public enum RoleState
{
    /// <summary>
    /// Its model is not called: the cycle has not come to it yet, or does not come to it, as
    /// to the Risk Manager of a plan that opens no position.
    /// </summary>
    Waiting,

    /// <summary>Its model is being called, also when it is called once more.</summary>
    Working,

    /// <summary>It gave a valid result.</summary>
    Done,

    /// <summary>
    /// It gave no valid result, also when it was called once more (FR-TEAM-9), or the cycle
    /// ended while it worked.
    /// </summary>
    Failed,
}

/// <summary>
/// A step of a cycle (SRS 3.2). A cycle comes to those that its decision leads to: one that a
/// loss limit ends calls no model, a plan that opens no position is not reviewed, and a test
/// cycle settles nothing and places nothing.
/// </summary>
public enum CycleStep
{
    /// <summary>The orders of the agent are settled with the exchange, and its loss limits are evaluated.</summary>
    Settling,

    /// <summary>The data package is built.</summary>
    DataPackage,

    /// <summary>The Market Analyst and the Sentiment Analyst are called, at the same time.</summary>
    Analysts,

    /// <summary>The Strategist is called.</summary>
    Strategist,

    /// <summary>The Risk Manager is called, for a plan that opens a position.</summary>
    RiskManager,

    /// <summary>The Risk Guard checks what goes on of the plan.</summary>
    RiskGuard,

    /// <summary>The orders of what the Risk Guard accepted are placed.</summary>
    Orders,

    /// <summary>The cycle is recorded.</summary>
    Recording,
}

/// <summary>
/// Keeps the cycles that run, in memory, and says to the open pages of their users that one
/// moved on. See <see cref="ICycleProgress"/>.
/// </summary>
/// <remarks>
/// <para>
/// What a cycle says here is beside what it does: nothing of it fails a cycle, or holds one up.
/// What is kept of a cycle is what the cycle hands over: the results that were validated, the
/// decision, and the checks. Nothing here makes one, or changes one.
/// </para>
/// <para>
/// A cycle that has ended is kept for <see cref="RunningCycle.KeptAfterEnd"/>, and no timer
/// takes it away: it is left out of what is answered once that time is over, by the clock, and
/// is let go of when a cycle begins. So nothing here runs by itself, and what follows a cycle
/// asks again when the time is over: see LiveFeed.
/// </para>
/// </remarks>
internal sealed class RunningCycles(ILiveSignals signals, TimeProvider clock) : ICycleProgress
{
    private static readonly Role[] Team = Enum.GetValues<Role>();

    private readonly ConcurrentDictionary<Guid, Running> _running = new();
    private readonly ILiveSignals _signals = signals;
    private readonly TimeProvider _clock = clock;

    public IReadOnlyList<RunningCycle> OfAgent(Guid userId, Guid agentId)
    {
        var now = _clock.GetUtcNow();

        return
        [
            .. _running.Values
                .Where(running => running.UserId == userId && running.AgentId == agentId)
                .Select(running => running.Now())
                .Where(cycle => !cycle.IsGoneAt(now))
                .OrderBy(cycle => cycle.StartedAt)
                .ThenBy(cycle => cycle.CycleId),
        ];
    }

    /// <summary>
    /// Begins to keep a cycle that starts. What it returns is told how the cycle ended once its
    /// record is stored, and is disposed of then, and the cycle is kept for a moment longer, as
    /// one that has ended.
    /// </summary>
    /// <param name="cycle">The cycle.</param>
    /// <param name="startedAt">When it started.</param>
    public Running Begin(CycleStart cycle, DateTimeOffset startedAt)
    {
        ArgumentNullException.ThrowIfNull(cycle);

        var running = new Running(this, cycle, startedAt);
        var now = _clock.GetUtcNow();

        // The cycles that ended are let go of here, so that none stays for good: those whose
        // time is over, of whatever agent, and those of this agent, whose team works again.
        foreach (var kept in _running)
        {
            if (kept.Value.EndedAt is { } endedAt
                && (kept.Value.AgentId == running.AgentId || endedAt + RunningCycle.KeptAfterEnd <= now))
            {
                _running.TryRemove(kept);
            }
        }

        _running[cycle.CycleId] = running;
        _signals.Raise(running.UserId, running.AgentId, LiveSubject.CycleStep);

        return running;
    }

    /// <summary>The roles whose models a cycle calls as it comes to a step.</summary>
    private static Role[] CalledAt(CycleStep step) => step switch
    {
        CycleStep.Analysts => [Role.MarketAnalyst, Role.SentimentAnalyst],
        CycleStep.Strategist => [Role.Strategist],
        CycleStep.RiskManager => [Role.RiskManager],
        _ => [],
    };

    /// <summary>A cycle that runs: what it tells of itself as it goes.</summary>
    internal sealed class Running(RunningCycles cycles, CycleStart cycle, DateTimeOffset startedAt) : IDisposable
    {
        private readonly Lock _gate = new();
        private readonly List<ReachedStep> _steps = [];

        // What each role does, by the number of the role. Each waits as the cycle starts.
        private readonly RoleState[] _roles = new RoleState[Team.Length];

        // The calls of each role that are over, and how the last of them ended.
        private readonly int[] _attempts = new int[Team.Length];
        private readonly RoleCallOutcome?[] _lastOutcomes = new RoleCallOutcome?[Team.Length];
        private readonly RoleValidation?[] _lastValidations = new RoleValidation?[Team.Length];

        // What the cycle has found so far. Each is a result that was validated, which nothing
        // changes once it is made: what is handed out holds the same objects.
        private MarketReport? _market;
        private SentimentFinding? _sentiment;
        private TradePlan? _plan;
        private RiskReview? _review;
        private TradePlan? _goesOn;
        private IReadOnlyList<GuardFinding> _checks = [];
        private NoEntryReason? _noEntry;
        private CycleOutcome? _outcome;
        private DateTimeOffset? _endedAt;

        public Guid UserId { get; } = cycle.Agent.UserId;

        public Guid AgentId { get; } = cycle.Agent.Id;

        /// <summary>When the cycle ended, or null while it runs.</summary>
        public DateTimeOffset? EndedAt
        {
            get
            {
                lock (_gate)
                {
                    return _endedAt;
                }
            }
        }

        /// <summary>
        /// Says that the cycle has come to a step, to the open pages of its user. The roles
        /// whose models the step calls work from here on.
        /// </summary>
        public void At(CycleStep step)
        {
            lock (_gate)
            {
                _steps.Add(new ReachedStep(step, cycles._clock.GetUtcNow()));

                foreach (var role in CalledAt(step))
                {
                    _roles[(int)role] = RoleState.Working;
                }
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }

        /// <summary>
        /// Says that a call of a role is over, and how it ended, to the open pages of its user:
        /// each call as it ends, also the one after which the role is called once more
        /// (FR-TEAM-9). The role works on until its run is over: see <see cref="Reported"/>.
        /// </summary>
        /// <param name="call">The call, as the record of the cycle keeps it. Nothing of its answer is kept here.</param>
        public void Tried(RoleOutput call)
        {
            ArgumentNullException.ThrowIfNull(call);

            lock (_gate)
            {
                var role = (int)call.Role;

                // The calls of a role end in their order, one after the other.
                if (call.Attempt >= _attempts[role])
                {
                    _attempts[role] = call.Attempt;
                    _lastOutcomes[role] = call.Outcome;
                    _lastValidations[role] = call.Validation;
                }
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }

        /// <summary>
        /// Says that a role is over, and what it gave, to the open pages of its user: it is
        /// done when it gave a valid result, which the cycle keeps from here on, and has
        /// failed when it gave none (FR-TEAM-9).
        /// </summary>
        /// <typeparam name="T">The result of the role.</typeparam>
        /// <param name="role">The role.</param>
        /// <param name="run">What its run gave: the valid result, with the call that gave it, or none.</param>
        public void Reported<T>(Role role, RoleRun<T> run)
            where T : class
        {
            ArgumentNullException.ThrowIfNull(run);

            lock (_gate)
            {
                _roles[(int)role] = run.Result is not null ? RoleState.Done : RoleState.Failed;

                switch (run.Result?.Value)
                {
                    case MarketReport report:
                        _market = report;
                        break;

                    case SentimentRead read:
                        // With the mark of the service, by the rule of the report that the
                        // Strategist reads: see SentimentReport.
                        _sentiment = new SentimentFinding(
                            read, run.Answer is { } answer && SentimentReport.RestsOnLiveData(run.Call, answer));
                        break;

                    case TradePlan plan:
                        _plan = plan;
                        break;

                    case RiskReview review:
                        _review = review;
                        break;

                    default:
                        break;
                }
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }

        /// <summary>
        /// Says what the team decided, to the open pages of its user: what became of the plan,
        /// and what goes on of it to the Risk Guard.
        /// </summary>
        /// <param name="decision">The decision.</param>
        public void Decided(TeamDecision decision)
        {
            ArgumentNullException.ThrowIfNull(decision);

            lock (_gate)
            {
                _outcome = decision.Outcome;
                _goesOn = decision.GoesOn;
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }

        /// <summary>
        /// Says what the Risk Guard made of what goes on, to the open pages of its user: every
        /// check of the cycle, each with the outcome of every rule and the size that it
        /// computed (FR-RSK-5, FR-RSK-9).
        /// </summary>
        /// <param name="checks">The checks that the cycle keeps for its record, in their order.</param>
        public void Checked(IReadOnlyList<RiskCheckRecord> checks)
        {
            ArgumentNullException.ThrowIfNull(checks);

            // A check that an error ended before it was made kept nothing: there is nothing to say.
            if (checks.Count == 0)
            {
                return;
            }

            lock (_gate)
            {
                _checks =
                [
                    .. checks.Select(check => GuardFinding.Of(
                        check.Check.Sequence,
                        check.Check.Action,
                        check.Check.Verdict,
                        [.. check.Rules.Select(rule => new RuleResult(rule.Rule, rule.Outcome, rule.Measured, rule.Threshold))],
                        check.Check.Quantity,
                        check.Check.Leverage,
                        check.Check.EntryPrice,
                        _goesOn)),
                ];
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }

        public RunningCycle Now()
        {
            lock (_gate)
            {
                return new RunningCycle(
                    cycle.CycleId,
                    cycle.IsTest ? CycleKind.Test : CycleKind.Scheduled,
                    cycle.ClosedAt,
                    startedAt,
                    [.. _steps],
                    [
                        .. Team.Select(role => new RoleProgress(
                            role, _roles[(int)role], _attempts[(int)role], _lastOutcomes[(int)role], _lastValidations[(int)role])),
                    ],
                    _endedAt,
                    new CycleFindings(_market, _sentiment, _plan, _review, _goesOn, _checks, _noEntry),
                    _outcome);
            }
        }

        /// <summary>
        /// The cycle has ended, as its record says it: with its outcome, and with why it placed
        /// no entry where it placed none (FR-CYC-10). It runs no longer, and is kept for a
        /// moment as one that has ended.
        /// </summary>
        /// <param name="outcome">How the cycle ended.</param>
        /// <param name="noEntry">Why no entry was placed for a plan to open a position that the Risk Guard accepted, or null.</param>
        public void Ended(CycleOutcome outcome, NoEntryReason? noEntry) => End(outcome, noEntry);

        /// <summary>
        /// The cycle is over, also when nothing said how it ended: it is then kept as one that
        /// has ended, with what it said last.
        /// </summary>
        public void Dispose() => End(outcome: null, noEntry: null);

        /// <summary>
        /// Ends the cycle, once. A role that still worked has failed: the cycle was stopped, or
        /// ended with an error, before the role gave a result.
        /// </summary>
        private void End(CycleOutcome? outcome, NoEntryReason? noEntry)
        {
            lock (_gate)
            {
                if (_endedAt is not null)
                {
                    return;
                }

                _endedAt = cycles._clock.GetUtcNow();
                _outcome = outcome ?? _outcome;
                _noEntry = noEntry;

                for (var role = 0; role < _roles.Length; role++)
                {
                    if (_roles[role] == RoleState.Working)
                    {
                        _roles[role] = RoleState.Failed;
                    }
                }
            }

            cycles._signals.Raise(UserId, AgentId, LiveSubject.CycleStep);
        }
    }
}
