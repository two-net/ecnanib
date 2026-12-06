using Ecnanib.Shared;

namespace Ecnanib.WebUi.Layout;

/// <summary>
/// The two letters that stand for a provider in the mark of a model: see <c>ProviderChip</c>.
/// They are of the name of the provider, and are no logo of anyone (NFR-LEG-4).
/// </summary>
public static class ProviderMarks
{
    /// <summary>
    /// The letters of a provider. Those of the four providers are told apart at a glance; any
    /// other provider has the first two letters of its code.
    /// </summary>
    public static string LettersOf(AiProviderCode provider) => provider.Value switch
    {
        "claude" => "Cl",
        "gemini" => "Ge",
        "gpt" => "Gp",
        "grok" => "Gk",
        { Length: >= 2 } code => char.ToUpperInvariant(code[0]) + code[1..2],
        { Length: 1 } code => code.ToUpperInvariant(),
        _ => "?",
    };

    /// <summary>The names that the stylesheet knows the mark by: <c>pc</c>, and <c>pc sm</c> for the smaller one.</summary>
    public static string ClassOf(bool small) => small ? "pc sm" : "pc";
}
