using System.Text.Json;

namespace Ecnanib.Platform.Settings;

/// <summary>
/// One thing wrong with the configuration: the key and the rule it breaks. A problem with a file
/// as a whole has no key. A problem never carries a value, so reporting it cannot disclose a
/// secret (NFR-CFG-4).
/// </summary>
public sealed record SettingsProblem(string? Key, string Rule)
{
    public override string ToString() => Key is null ? Rule : $"{Key}: {Rule}";
}

/// <summary>
/// The configuration is invalid, so the application must not start. The message lists every
/// problem found, not only the first.
/// </summary>
public sealed class InvalidSettingsException(string summary, IReadOnlyList<SettingsProblem> problems)
    : Exception(Describe(summary, problems))
{
    public IReadOnlyList<SettingsProblem> Problems { get; } = problems;

    /// <summary>
    /// Turns the host's own failure to read a configuration file into the application's refusal
    /// to start. The host reads its files while it is created, and fails when one of them is
    /// not a JSON object with distinct keys.
    /// </summary>
    internal static InvalidSettingsException RejectedByHost(InvalidDataException rejected)
    {
        JsonException? malformed = null;
        for (var cause = rejected.InnerException; cause is not null && malformed is null; cause = cause.InnerException)
        {
            malformed = cause as JsonException;
        }

        // The parser's own message can quote the file, so only the position is reported.
        var problem = malformed is null
            ? new SettingsProblem(null, "the file must hold one JSON object in which no key appears twice")
            : new SettingsProblem(null,
                $"the file is not valid JSON at line {malformed.LineNumber + 1}, " +
                $"position {malformed.BytePositionInLine + 1}");

        // The host's message names the file and nothing else.
        return new InvalidSettingsException(rejected.Message, [problem]);
    }

    private static string Describe(string summary, IReadOnlyList<SettingsProblem> problems) =>
        string.Join(Environment.NewLine, [summary, .. problems.Select(problem => $"  {problem}")]);
}
