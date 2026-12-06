using Ecnanib.Agents;
using Ecnanib.WebUi.Pages.Account;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>
/// What a page says when a control of an agent did nothing, in one place: the list of the
/// agents and the screen of an agent both start, pause, and resume, and both say the same of a
/// control that was refused (NFR-USA-2). The words are those of <see cref="AgentPages"/> and of
/// the pages of the keys.
/// </summary>
public static class AgentControlAnswers
{
    /// <summary>
    /// Why a control changed nothing, in plain language, or null when it did what it was for.
    /// A role that keeps the agent from running is named with what to do about it (FR-TEAM-1),
    /// and a key with the permission that it lacks (FR-KEY-5).
    /// </summary>
    /// <param name="result">What the control came to.</param>
    /// <param name="control">The control.</param>
    /// <param name="agent">The agent, as it is now.</param>
    /// <param name="times">The times of the page.</param>
    public static string? WhyNot(AgentControlResult result, AgentControl control, AgentView agent, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(result);
        ArgumentNullException.ThrowIfNull(agent);
        ArgumentNullException.ThrowIfNull(times);

        return result.Outcome switch
        {
            AgentControlOutcome.Done => null,
            AgentControlOutcome.KeyBlocks when result.Block is { } block => KeyPages.Says(block, agent.Mode),
            AgentControlOutcome.AnotherAgentActive => AgentPages.AnotherAgentActive(agent),
            AgentControlOutcome.RolesBlock when result.Roles is { } roles =>
                string.Join(' ', roles.Select(AgentPages.Says).Prepend(AgentPages.RolesBlock(control))),
            AgentControlOutcome.AccountConflicts when result.Conflict is { } conflict => AgentPages.Says(conflict, control, agent),
            AgentControlOutcome.HaltedForTheDay when result.HaltEnds is { } ends => AgentPages.HaltedForTheDay(control, ends, times),
            _ => AgentPages.NotOffered(control, agent.State),
        };
    }
}
