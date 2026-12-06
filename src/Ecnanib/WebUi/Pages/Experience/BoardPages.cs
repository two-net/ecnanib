using System.Globalization;
using Ecnanib.Experience;
using Ecnanib.Platform.Settings;
using Ecnanib.Shared;
using Ecnanib.WebUi.Pages.Agents;

namespace Ecnanib.WebUi.Pages.Experience;

/// <summary>
/// What the experience screen says in the scope of the platform, in one place (NFR-USA-4,
/// FR-EXP-10): what the platform-wide board is and what it never shows, when a record and a
/// strength are shown, and what a user reads about leaving the board and coming back to it. A
/// record and a strength are written as in the scope of the user, by <see cref="ExperiencePages"/>,
/// under the same headings. See "The platform-wide board" in docs/experience.md.
/// </summary>
/// <remarks>
/// No text of the scope says a number of trades or of samples that is not of a row which is
/// shown: how many there are of a mode, or of a row that too few contribute to, is said nowhere.
/// </remarks>
public static class BoardPages
{
    /// <summary>What the scope of the platform says under its track records: what they are, and what they are measured in.</summary>
    public static string Explained =>
        "This is how the trades of the agents of all users came out for each AI provider and each model, added up across users. "
        + ExperiencePages.InRExplained;

    /// <summary>What the board follows, which says why a trade can leave it.</summary>
    public static string Follows =>
        "The board is worked out from the positions that are stored, each time it is shown. When an agent or an account is deleted, "
        + "its trades leave the board, and so do the trades of a user who leaves it.";

    /// <summary>What the strength scores of the platform follow, which says why a sample can leave them.</summary>
    public static string StrengthsFollow =>
        "The strength scores of the platform are worked out from the cycles and the positions that are stored, each time they are shown. "
        + "When an agent or an account is deleted, its calls, its trades, and its shadow trades leave the scores, and so do those of a user who leaves the board.";

    /// <summary>The heading of what a user reads and chooses about their own trades.</summary>
    public static string ContributionHeading => "Your trades on the board";

    /// <summary>What a user who contributes reads.</summary>
    public static string Contributing =>
        "The closed trades of your agents are counted on the board: in records like the ones here, and never under your name. "
        + "You can leave the board. None of your trades is then counted in it, from the next time it is shown.";

    /// <summary>What a user who left the board reads.</summary>
    public static string LeftOut =>
        "You have left the board: none of your trades is counted in it. You can come back to it at any time.";

    /// <summary>What leaving changes nothing of, which a user reads either way.</summary>
    public static string LeavingKeeps =>
        "Leaving the board changes nothing of your own experience records, and you still see the board.";

    /// <summary>The button that leaves the board.</summary>
    public static string Leave => "Leave the board";

    /// <summary>The button that comes back to the board.</summary>
    public static string Return => "Count my trades on the board again";

    /// <summary>The name of the form that leaves the board.</summary>
    public const string LeaveForm = "leave-board";

    /// <summary>The name of the form that comes back to the board.</summary>
    public const string ReturnForm = "return-to-board";

    // The name that the board had for the choice of a timeframe in its address, while it was a page of its own.
    private const string FormerTimeframeKey = "timeframe";

    /// <summary>
    /// Where an address of the board leads now that the board is the scope of the platform on
    /// the experience screen: to that scope, with the choices that the address made, each as it
    /// was written. The screen reads them, and an address that named what there is not has no
    /// page there either.
    /// </summary>
    /// <param name="query">What the address of the board said after its path.</param>
    public static string MovedTo(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        var choices = new (string Was, string Is)[]
        {
            (ExperiencePages.RoleKey, ExperiencePages.RoleKey),
            (ExperiencePages.ModeKey, ExperiencePages.ModeKey),
            (ExperiencePages.MarketKey, ExperiencePages.MarketKey),
            (FormerTimeframeKey, ExperiencePages.TimeframeKey),
            (ExperiencePages.TimeframeKey, ExperiencePages.TimeframeKey),
            (ExperiencePages.PeriodKey, ExperiencePages.PeriodKey),
        };

        // A choice that was made twice is handed on twice, so that the screen finds it so.
        var made = choices
            .SelectMany(choice => query[choice.Was].Select(said => $"{choice.Is}={Uri.EscapeDataString(said ?? string.Empty)}"))
            .Prepend($"{ExperiencePages.ScopeKey}={ExperiencePages.Token(StrengthScope.Platform)}");

        return $"{WebUiModule.ExperiencePath}?{string.Join('&', made)}";
    }

    /// <summary>
    /// Whose samples the experience screen shows in the scope of the platform, and whether the
    /// reader's own are among them: they are until the reader leaves the board.
    /// </summary>
    public static string ScopeNote(bool contributes) => contributes
        ? "Platform-wide sample numbers, with your own agents’ results among them."
        : "Platform-wide sample numbers. Your own agents’ results are not among them: you have left the board.";

    /// <summary>
    /// When a model has a strength in the scope of the platform (FR-EXP-10): only when at least
    /// the users and the samples of the configuration file contribute to it.
    /// </summary>
    public static string StrengthsShown(ExperienceBoardSettings board)
    {
        ArgumentNullException.ThrowIfNull(board);

        return $"A model has a row here only when at least {EnoughSamples(board)} contribute to it: "
            + "a row that fewer contribute to is not shown, and neither is how many samples it would count.";
    }

    /// <summary>
    /// What the board never shows, and when a record is shown (FR-EXP-10): only when at least
    /// the users and the trades of the configuration file contribute to it.
    /// </summary>
    public static string NeverShows(BoardScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return "The board shows no user, no balance, and no single trade. "
            + $"A provider or a model has a record here only when at least {Enough(scope)} contribute to it: "
            + "a record that fewer contribute to is not shown, and neither is how many trades it would count.";
    }

    /// <summary>
    /// What the table of strength says of the trades of the teams of a model whose record too
    /// few contribute to: it is not shown, and neither is how many trades it would count.
    /// </summary>
    public static string NotShown => "Not shown";

    /// <summary>For whom a trade counts on the board, which says why its rows do not add up: as in the scope of the user.</summary>
    public static string CountsFor(Role? role) => role is { } chosen
        ? ExperiencePages.CountsFor(chosen)
        : "A trade counts once for every model of the team that decided it, and once for every provider of that team. "
            + "So the rows do not add up to a number of trades, and a record says how the teams with a model did, and not what the model did alone.";

    /// <summary>The name of the table of the strength of every model in one role across all users, which says the role and the mode.</summary>
    public static string StrengthCaption(Role role, TradingMode mode) =>
        $"The strength of each model as {ExperiencePages.NameOf(role)} across all users in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the strength scores across all users, each of one market and one timeframe.</summary>
    public static string SlicesCaption(TradingMode mode) =>
        $"The strength score of each model in each role across all users in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the records of the providers, which says the mode that they are of.</summary>
    public static string ProvidersCaption(TradingMode mode) => $"The track record of each provider across all users in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the records of the models.</summary>
    public static string ModelsCaption(TradingMode mode) => $"The track record of each model across all users in {AgentPages.NameOf(mode)}";

    /// <summary>What the scope of the platform says when no model has a strength that may be shown.</summary>
    public static string NoStrengths(TradingMode mode, ExperienceBoardSettings board)
    {
        ArgumentNullException.ThrowIfNull(board);

        return $"No model has a strength here in {AgentPages.NameOf(mode)}: to none of them do at least {EnoughSamples(board)} contribute.";
    }

    /// <summary>What the board says when no provider has a record that may be shown.</summary>
    public static string NoProviders(BoardScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return $"No provider has a record here in {AgentPages.NameOf(scope.Mode)}: to none of them do at least {Enough(scope)} contribute.";
    }

    /// <summary>What the board says when no model has a record that may be shown.</summary>
    public static string NoModels(BoardScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return $"No model has a record here in {AgentPages.NameOf(scope.Mode)}: to none of them do at least {Enough(scope)} contribute.";
    }

    /// <summary>What is enough for a record to be shown, in words: <c>5 users and 50 closed trades</c>.</summary>
    private static string Enough(BoardScope scope) =>
        $"{Users(scope.MinUsers)} and {ExperiencePages.Trades(scope.MinTrades)}";

    /// <summary>What is enough for a strength to be shown, in words: <c>5 users and 50 samples</c>.</summary>
    private static string EnoughSamples(ExperienceBoardSettings board) =>
        $"{Users(board.MinUsers)} and {(board.MinTrades == 1 ? "1 sample" : $"{board.MinTrades.ToString(CultureInfo.InvariantCulture)} samples")}";

    private static string Users(int count) =>
        count == 1 ? "1 user" : $"{count.ToString(CultureInfo.InvariantCulture)} users";
}
