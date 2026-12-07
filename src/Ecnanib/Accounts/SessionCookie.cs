namespace Ecnanib.Accounts;

/// <summary>
/// The cookie that carries the token of a session: sent only over TLS, and hidden from scripts
/// (NFR-SEC-1). A browser keeps it when it closes, so a user is still signed in when they come
/// back, for as long as the session stands. This is the only place that reads or writes it.
/// </summary>
internal static class SessionCookie
{
    /// <summary>
    /// How long a browser keeps the cookie: 400 days, which is as long as a browser keeps any.
    /// It says nothing of how long a session lasts. The server ends the session, after the
    /// configured period of inactivity, and a cookie that names a session which has ended is
    /// taken from the browser when it is next seen. So this only has to be longer than the
    /// longest period that the configuration file allows, which <c>SecuritySettings</c> says.
    /// </summary>
    public static readonly TimeSpan Kept = TimeSpan.FromDays(400);

    /// <summary>
    /// The <c>__Host-</c> prefix makes a browser refuse the cookie unless this host set it over
    /// TLS for the whole host, so another site under the same domain cannot plant one.
    /// </summary>
    public const string Name = "__Host-ecnanib-session";

    /// <summary>The token a request carries, or null when it carries none.</summary>
    public static string? TokenOf(HttpRequest request) =>
        request.Cookies.TryGetValue(Name, out var token) && !string.IsNullOrEmpty(token) ? token : null;

    public static void Set(HttpResponse response, string token)
    {
        var options = Options();

        // Without this the cookie would end with the browser, and with it the session of a user
        // who had done nothing but close a window.
        options.MaxAge = Kept;

        response.Cookies.Append(Name, token, options);
    }

    /// <summary>Takes the cookie from the browser.</summary>
    public static void Clear(HttpResponse response) => response.Cookies.Delete(Name, Options());

    // The same for setting and for clearing: a browser ignores the removal of a cookie with this
    // prefix unless the removal is marked Secure as well.
    private static CookieOptions Options() => new()
    {
        Secure = true,
        HttpOnly = true,

        // Sent when a link in an email opens a page, and not with a form that another site posts.
        SameSite = SameSiteMode.Lax,
        Path = "/",
        IsEssential = true,

        // How long it is kept is said where it is set. A removal says none.
    };
}
