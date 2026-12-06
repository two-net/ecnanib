using Ecnanib.Shared;
using Ecnanib.WebUi.Layout;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>What a station of the desk does at the moment (FR-ANI-1).</summary>
public enum StationState
{
    /// <summary>It waits: no cycle runs, or the cycle has not come to it yet.</summary>
    Idle,

    /// <summary>It works: its model is being called, or its rules are being applied.</summary>
    Working,

    /// <summary>It is done, and says what it found.</summary>
    Done,

    /// <summary>It failed: its model did not answer, or its rules refused the plan.</summary>
    Failed,

    /// <summary>The cycle did not need it.</summary>
    Skipped,
}

/// <summary>A station of the desk, as the desk shows it.</summary>
/// <param name="Code">Which station it is, as the stylesheet knows it: one of the codes of <see cref="Desks"/>.</param>
/// <param name="Name">Its name: the role, the Risk Guard, or the exchange.</param>
/// <param name="State">What it does at the moment.</param>
/// <param name="Says">What it says: what it found, what it does, or why it has nothing to do.</param>
/// <param name="Provider">
/// The code of the provider of the model of a role, or null for a role without a model and for
/// a station that is no role. It is the code in letters: a desk travels with its page to the
/// connection of the page, as text.
/// </param>
/// <param name="Model">The name of that model.</param>
/// <param name="Note">What a station that is no role says in place of a model: that its rules are fixed, or which market it sends to.</param>
public sealed record DeskStation(
    string Code, string Name, StationState State, string Says, string? Provider = null, string? Model = null, string? Note = null);

/// <summary>A rule of the Risk Guard on the desk: a mark, with what the rule is and what it measured.</summary>
/// <param name="Passed">Whether the plan kept the rule, or null for a rule that does not apply.</param>
/// <param name="Says">The rule and what it measured, in words.</param>
public sealed record DeskRule(bool? Passed, string Says);

/// <summary>A field of a ticket: its short name and its value.</summary>
public sealed record DeskCell(string Label, string Value);

/// <summary>The ticket on the desk: the plan of a cycle as it travels from the Strategist to the exchange.</summary>
/// <param name="Id">What tells the ticket of one cycle from the ticket of another.</param>
/// <param name="At">The code of the station that the ticket is at, or nothing for a ticket that is leaving the desk.</param>
/// <param name="Action">What the plan does, as a ticket heads it: <c>OPEN LONG</c>.</param>
/// <param name="Tag">What the ticket is for: the symbol, the timeframe, and the cycle.</param>
/// <param name="Cells">Its fields.</param>
/// <param name="Stamp">The stamp of the station that it passed last, or null for a ticket that has none yet.</param>
/// <param name="StampTone">How that stamp is to be taken.</param>
/// <param name="Refused">Whether the plan was refused, so the ticket is dropped and not lifted off as it leaves.</param>
public sealed record DeskTicket(
    string Id,
    string At,
    string Action,
    string Tag,
    IReadOnlyList<DeskCell> Cells,
    string? Stamp = null,
    Tone StampTone = Tone.Info,
    bool Refused = false);

/// <summary>The desk of an agent's team at one moment: its six stations, its wires, and its ticket (FR-ANI-1).</summary>
/// <param name="Stations">The stations, in the order of <see cref="Desks.Stations"/>.</param>
/// <param name="Wires">The state of each wire, as the script of the desk reads it: <c>MA-ST:on SA-ST:on ST-RM:flow</c>.</param>
/// <param name="Rules">The rules of the Risk Guard of the cycle, or none while it has not been asked.</param>
/// <param name="Ticket">The ticket, or null while there is none on the desk.</param>
/// <param name="Dock">What the one tray of a narrow desk says: where the ticket is.</param>
public sealed record DeskView(
    IReadOnlyList<DeskStation> Stations, string Wires, IReadOnlyList<DeskRule> Rules, DeskTicket? Ticket, string Dock);

/// <summary>The names that the stylesheet and the script know the parts of the desk by.</summary>
public static class Desks
{
    /// <summary>The station of the Market Analyst.</summary>
    public const string MarketAnalyst = "MA";

    /// <summary>The station of the Sentiment Analyst.</summary>
    public const string SentimentAnalyst = "SA";

    /// <summary>The station of the Strategist.</summary>
    public const string Strategist = "ST";

    /// <summary>The station of the Risk Manager.</summary>
    public const string RiskManager = "RM";

    /// <summary>The station of the Risk Guard, which is fixed rules and no model.</summary>
    public const string RiskGuard = "RG";

    /// <summary>The station of the exchange.</summary>
    public const string Exchange = "EX";

    /// <summary>The stations in the order that a cycle goes through them.</summary>
    public static readonly IReadOnlyList<string> Stations = [MarketAnalyst, SentimentAnalyst, Strategist, RiskManager, RiskGuard, Exchange];

    /// <summary>The code of the station of a role.</summary>
    public static string CodeOf(Role role) => role switch
    {
        Role.MarketAnalyst => MarketAnalyst,
        Role.SentimentAnalyst => SentimentAnalyst,
        Role.Strategist => Strategist,
        Role.RiskManager => RiskManager,
        _ => throw new ArgumentOutOfRangeException(nameof(role), role, "The role has no station."),
    };

    /// <summary>Whether a ticket can lie at a station: the two analysts write no ticket, so they have no tray.</summary>
    public static bool HasTray(string code) => code is not (MarketAnalyst or SentimentAnalyst);

    /// <summary>The names that the stylesheet knows a station in a state by: <c>st is-work</c>.</summary>
    public static string ClassOf(StationState state) => state switch
    {
        StationState.Working => "st is-work",
        StationState.Done => "st is-done",
        StationState.Failed => "st is-fail",
        StationState.Skipped => "st is-skip",
        _ => "st is-idle",
    };

    /// <summary>The names that the stylesheet knows a mark of a rule by: <c>rule ok</c>, <c>rule no</c>, and <c>rule</c> for one that does not apply.</summary>
    public static string ClassOf(DeskRule rule) => rule.Passed switch
    {
        true => "rule ok",
        false => "rule no",
        null => "rule",
    };

    /// <summary>The names that the stylesheet knows a stamp by: <c>stamp hit good</c>.</summary>
    public static string StampClassOf(Tone tone) => tone switch
    {
        Tone.Good => "stamp hit good",
        Tone.Bad => "stamp hit bad",
        _ => "stamp hit",
    };

    /// <summary>The state of one wire, as the script reads it among the others: <c>ST-RM:flow</c>.</summary>
    public static string Wire(string from, string to, string state) => $"{from}-{to}:{state}";

    /// <summary>A wire that nothing has passed.</summary>
    public const string Idle = "idle";

    /// <summary>A wire that something has passed.</summary>
    public const string On = "on";

    /// <summary>A wire that something is passing now.</summary>
    public const string Flow = "flow";
}
