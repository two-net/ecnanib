namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>
/// The texts of the two pages that switch the mode of an agent, in one place (NFR-USA-4): the
/// one that switches it to Live, where it trades with real money, and takes the confirmation of
/// the risk, and the one that switches it back to Demo (FR-AGT-7, NFR-LEG-1). What the pages of
/// an agent say of its mode wherever they are, the risks of Live among it, is in
/// <see cref="AgentPages"/>.
/// </summary>
public static class AgentModePages
{
    /// <summary>The title of the page that switches an agent to Live.</summary>
    public static string ToLiveTitle => "Switch this agent to Live?";

    /// <summary>What the page says first, in bold: what Live is.</summary>
    public static string LiveIsReal => "Live trades with real funds.";

    /// <summary>
    /// What it says after that, with the name of the agent, before the state of the agent,
    /// which the switch does not change.
    /// </summary>
    public static string LiveExplained(string agentName) =>
        $"In Live {agentName} trades in your real Binance account, with your Binance key for Live. Its state stays as it is:";

    /// <summary>What it says after that state and what the state means: switching the mode starts nothing.</summary>
    public static string NothingUntilStarted => "It trades with real money only once you start it.";

    /// <summary>What stands before the link to the risk disclosure, under the risks of Live.</summary>
    public static string RiskInFullBefore => "The";

    /// <summary>What stands after that link.</summary>
    public static string RiskInFull => "says this in full.";

    /// <summary>The label of the box that a user ticks to confirm the risk of trading with real money (FR-AGT-7).</summary>
    public static string ConfirmRiskLabel => "I understand the risk and want this agent to trade Live.";

    /// <summary>What the page says under that box: the switch is kept in the audit trail (FR-AGT-7).</summary>
    public static string SwitchRecorded => "The switch is recorded in the audit trail.";

    /// <summary>The button of the page, which switches the agent to Live.</summary>
    public static string SwitchToLive => "Switch to Live";

    /// <summary>
    /// The link to the keys of the user, from the page that a Binance key for Live keeps from
    /// switching the agent.
    /// </summary>
    public static string OpenKeys => "Open API keys";

    /// <summary>What the page says in place of its form for an agent that is in Live already.</summary>
    public static string AlreadyLive => "This agent is in Live.";

    /// <summary>The link back to the screen of the agent, which switches nothing.</summary>
    public static string KeepInDemo => "Keep Demo";

    /// <summary>The title of the page that switches an agent back to Demo.</summary>
    public static string ToDemoTitle => "Switch this agent to Demo?";

    /// <summary>
    /// What the page says first, with the name of the agent, before the state of the agent,
    /// which the switch does not change.
    /// </summary>
    public static string DemoExplained(string agentName) =>
        $"In Demo {agentName} trades in Binance's test environment, with your Binance key for Demo, and no money is at stake. " +
        "Its state stays as it is:";

    /// <summary>What it says after that state: what the agent did in Live keeps its mode.</summary>
    public static string LiveStaysLabeled => "What it did in Live stays labeled as Live.";

    /// <summary>What it says of switching the agent to Live once more.</summary>
    public static string BackToLiveExplained =>
        "Switching it to Live again takes your confirmation of the risk, and a fresh proof of who you are.";

    /// <summary>What the page says in place of its form for an agent that is in Demo already.</summary>
    public static string AlreadyDemo => "This agent is in Demo.";

    /// <summary>The button of the page, which switches the agent back to Demo.</summary>
    public static string SwitchToDemo => "Switch to Demo";

    /// <summary>The link back to the screen of the agent, which switches nothing.</summary>
    public static string KeepInLive => "Keep Live";
}
