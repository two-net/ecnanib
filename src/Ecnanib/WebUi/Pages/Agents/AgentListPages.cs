using System.Globalization;
using Ecnanib.Agents;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>
/// The texts of the list of the agents of a user, in one place (NFR-USA-4): the table with one
/// agent in each row, and the controls of a row (FR-AGT-1). What a market, a mode, and a state
/// are called is said by <see cref="AgentPages"/>, as on every screen. See docs/agents.md.
/// </summary>
public static class AgentListPages
{
    /// <summary>The heading of the page, and its title in the browser.</summary>
    public static string Title => "Agents";

    /// <summary>What an agent is, under the heading.</summary>
    public static string Explained =>
        "Each agent trades one symbol on one market and one timeframe, with its own team of four models.";

    /// <summary>The button of the page that leads to the form of a new agent.</summary>
    public static string NewAgent => "New agent";

    /// <summary>What the page says while its user has no agent, before the link that creates one.</summary>
    public static string None => "No agents yet.";

    /// <summary>The link that creates the first agent, after that sentence.</summary>
    public static string CreateOne => "Create one";

    /// <summary>What ends the sentence that the link is the last words of.</summary>
    public static string Stop => ".";

    /// <summary>The heading of the column of the agents, which names each row.</summary>
    public static string AgentHeading => "Agent";

    /// <summary>The heading of the column of the market, which says the symbol with it.</summary>
    public static string MarketHeading => "Market";

    /// <summary>The heading of the column of the timeframe.</summary>
    public static string TimeframeHeading => "Timeframe";

    /// <summary>The heading of the column of the team: the model of each role, as its mark.</summary>
    public static string TeamHeading => "Team";

    /// <summary>The heading of the column of the state.</summary>
    public static string StateHeading => "State";

    /// <summary>The heading of the column of the equity.</summary>
    public static string EquityHeading => "Equity";

    /// <summary>The heading of the column of what the agent made of its capital.</summary>
    public static string SinceStartHeading => "Since start";

    /// <summary>The heading of the column of the closed trades.</summary>
    public static string ClosedHeading => "Closed trades";

    /// <summary>The heading of the column of the controls, for a screen reader: the column shows none.</summary>
    public static string ControlsHeading => "Controls";

    /// <summary>The symbol and the market of an agent in one cell: <c>BTCUSDT, Futures</c>.</summary>
    public static string Trades(AgentView agent)
    {
        ArgumentNullException.ThrowIfNull(agent);

        return $"{agent.Symbol}, {AgentPages.NameOf(agent.Market)}";
    }

    /// <summary>What the page says of an equity that is not known: the price of what the agent holds was not read yet.</summary>
    public static string NotKnown => "Not known";

    /// <summary>
    /// How many trades an agent closed, with the share of those that have a result which it
    /// won: <c>37 (38% won)</c>, and the count alone while none has a result.
    /// </summary>
    public static string Closed(int closed, decimal? winRate) =>
        winRate is { } rate
            ? $"{closed.ToString(CultureInfo.InvariantCulture)} ({Math.Round(rate * 100m, MidpointRounding.AwayFromZero).ToString("0", CultureInfo.InvariantCulture)}% won)"
            : closed.ToString(CultureInfo.InvariantCulture);

    /// <summary>What a control of a row says: <c>Start</c>, <c>Pause</c>, <c>Resume</c>.</summary>
    public static string Describe(AgentControl control) => control switch
    {
        AgentControl.Start => "Start",
        AgentControl.Pause => "Pause",
        AgentControl.Resume => "Resume",
        AgentControl.Stop => "Stop",
        _ => throw new ArgumentOutOfRangeException(nameof(control), control, "The control has no name."),
    };

    /// <summary>What a control of a row is called for a screen reader, which reads no row with it: <c>Start Swing</c>.</summary>
    public static string Describe(AgentControl control, string agentName) => $"{Describe(control)} {agentName}";

    /// <summary>The link of a row to the settings of its agent.</summary>
    public static string Edit => "Edit";

    /// <summary>That link for a screen reader.</summary>
    public static string EditOf(string agentName) => $"Edit {agentName}";

    /// <summary>The button of a row that makes a copy of its agent.</summary>
    public static string Clone => "Clone";

    /// <summary>That button for a screen reader.</summary>
    public static string CloneOf(string agentName) => $"Clone {agentName}";

    /// <summary>The link of a row to the page that deletes its agent.</summary>
    public static string Delete => "Delete";

    /// <summary>That link for a screen reader.</summary>
    public static string DeleteOf(string agentName) => $"Delete {agentName}";

    /// <summary>
    /// What the page says under the table: how many agents an account can have (FR-ACC-7), and
    /// how many of them can trade one symbol at a time (FR-AGT-9).
    /// </summary>
    public static string Limits(int maxAgents) =>
        $"Up to {maxAgents.ToString(CultureInfo.InvariantCulture)} agents per user. " +
        "At most one active agent per symbol and market on each Binance key.";

    /// <summary>The notice that an agent which was started runs: its heading.</summary>
    public static string Runs(string agentName) => $"{agentName} is running";

    /// <summary>What that notice adds.</summary>
    public static string RunsSays => "The team reviews at each candle close.";

    /// <summary>The notice that an agent was paused: its heading.</summary>
    public static string Paused(string agentName) => $"{agentName} is paused";

    /// <summary>What that notice adds: what becomes of an open position.</summary>
    public static string PausedSays => "An open position stays protected by its orders on the exchange.";

    /// <summary>The heading of the notice that a control of an agent did nothing: <c>Cannot start Swing</c>.</summary>
    public static string Cannot(AgentControl control, string agentName) => control switch
    {
        AgentControl.Start => $"Cannot start {agentName}",
        AgentControl.Pause => $"Cannot pause {agentName}",
        AgentControl.Resume => $"Cannot resume {agentName}",
        _ => $"Cannot stop {agentName}",
    };

    /// <summary>The name of the form of a row that starts, pauses, or resumes its agent.</summary>
    public static string ControlForm(Guid agentId) => $"control-agent-{agentId}";

    /// <summary>The name of the field of that form which says the control, as the value of its button.</summary>
    public const string ControlField = "Control";

    /// <summary>What the button of a control sends: <c>start</c>, <c>pause</c>, or <c>resume</c>.</summary>
    public static string WordOf(AgentControl control) => control switch
    {
        AgentControl.Start => "start",
        AgentControl.Pause => "pause",
        AgentControl.Resume => "resume",
        _ => "stop",
    };

    /// <summary>The control that a word of a form names, or null for anything else.</summary>
    public static AgentControl? ControlOf(string? word) => word switch
    {
        "start" => AgentControl.Start,
        "pause" => AgentControl.Pause,
        "resume" => AgentControl.Resume,
        _ => null,
    };

    /// <summary>
    /// The control that a row offers for an agent in a state: to pause one that runs, to start
    /// one that is a draft or stopped, and to resume any other.
    /// </summary>
    public static AgentControl ControlFor(AgentState state) => state switch
    {
        AgentState.Running => AgentControl.Pause,
        AgentState.Draft or AgentState.Stopped => AgentControl.Start,
        _ => AgentControl.Resume,
    };
}
