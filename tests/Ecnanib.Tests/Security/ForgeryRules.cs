using Ecnanib.WebUi;

namespace Ecnanib.Tests.Security;

/// <summary>
/// Which endpoints take a request that changes something without the framework's check of the
/// token against request forgery (NFR-SEC-4), in one place. This file is the source of truth:
/// <c>docs/security.md</c> explains the rule, and <see cref="RequestForgeryTests"/> enforces it.
/// </summary>
/// <remarks>
/// Every page has the check: the framework refuses a form that is posted to a page without the
/// token of that page. An endpoint that is not a page has it only when it says so. To list one
/// here is to decide, where it shows, that it is safe without.
/// </remarks>
internal static class ForgeryRules
{
    /// <summary>The methods that only read, which need no token.</summary>
    public static readonly IReadOnlySet<string> ReadingMethods =
        new HashSet<string>(StringComparer.OrdinalIgnoreCase) { "GET", "HEAD", "OPTIONS", "TRACE" };

    /// <summary>
    /// The routes that take other methods without the framework's check, each with why that is safe.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> WithoutTheCheck = new Dictionary<string, string>
    {
        [WebUiModule.SignOutPath] =
            "It checks the token itself, for a request that is signed in. A request that is not signed in has nothing " +
            "to protect, and its page may be older than its session. SignInPageTests shows both.",

        [WebUiModule.StaySignedInPath] =
            "It checks the token itself, for a request that is signed in, as signing out does. A request that is not " +
            "signed in has no session to keep, and is told that nothing is left. SessionNoticeTests shows both.",

        [WebUiModule.ThemePath] =
            "It checks the token itself, for every request, a visitor's too: the button of the bar that changes the theme " +
            "is a form of every page, and carries the token of its page. RequestForgeryTests and ThemeButtonTests show it.",

        [WebUiModule.LivePath] =
            "It checks the token itself, for every request: the button of the strip that pauses the pages is a form of " +
            "every page of a user, and carries the token of its page. RequestForgeryTests and PauseButtonTests show it.",

        [WebUiModule.NotificationsSeenPath] =
            "It checks the token itself, for a request that is signed in: the bar sends the form that the frame holds for " +
            "it, with the token of its page. A request that is not signed in has nothing to mark, and is answered with " +
            "nothing. RequestForgeryTests and NotificationsSeenTests show both.",

        ["/_blazor"] = Circuit,
        ["/_blazor/negotiate"] = Circuit,
        ["/_blazor/disconnect/"] = Circuit,
        ["/_blazor/initializers/"] = Circuit,
    };

    private const string Circuit =
        "The connection of a page that follows what changes, which the framework makes. A connection that another site " +
        "opens does not carry the session cookie, which is SameSite=Lax, and a connection is made only for the part that " +
        "the application sealed into a page that it served to that browser, which another site cannot read. Nothing is " +
        "changed over it: that part of a page takes no input, and every form is posted with the token of its page.";
}
