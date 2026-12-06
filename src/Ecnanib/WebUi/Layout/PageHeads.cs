namespace Ecnanib.WebUi.Layout;

/// <summary>The names that the stylesheet knows the parts of a page by, where a part has more than one look.</summary>
public static class PageHeads
{
    /// <summary>The head of a page: <c>vh</c>, and <c>vh ah</c> for the tighter one of the screen of an agent.</summary>
    public static string ClassOf(bool tight) => tight ? "vh ah" : "vh";
}
