namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>The names that the stylesheet knows the mark beside a rule by: see <c>RuleMark</c>.</summary>
public static class RuleMarks
{
    /// <summary>
    /// The mark of what holds, <c>rule ok</c>, of what does not, <c>rule no</c>, and of what was
    /// not asked, <c>rule</c>, which is empty.
    /// </summary>
    public static string ClassOf(bool? holds) => holds switch
    {
        true => "rule ok",
        false => "rule no",
        null => "rule",
    };
}
