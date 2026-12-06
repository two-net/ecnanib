namespace Ecnanib.Experience;

/// <summary>
/// Whose samples a strength score is worked out from (FR-EXP-4): those of the user who asks, or
/// those of every user who has not left the platform-wide board (FR-EXP-10). See "The strength
/// scores of the board" in docs/experience.md.
/// </summary>
/// <remarks>
/// The measure, the formula, and the rule of Live or Demo are the same in both (FR-EXP-3,
/// FR-EXP-9). What differs is whose calls, plans, and vetoed plans are counted, and that a score
/// of the platform is said only where enough users and samples contribute to it.
/// </remarks>
public enum StrengthScope
{
    /// <summary>What the user's own agents did, which <see cref="IRoleStrengths"/> answers. Nothing of anyone else is in it.</summary>
    Own,

    /// <summary>
    /// What the agents of every user who contributes to the board did, which
    /// <see cref="IBoardStrengths"/> answers: only where at least
    /// <c>Experience:Board:MinUsers</c> users and <c>Experience:Board:MinTrades</c> samples
    /// contribute, and with nothing of one user.
    /// </summary>
    Platform,
}
