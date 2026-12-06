namespace Ecnanib.WebUi.Live;

/// <summary>
/// The cookie that says the pages of a device are paused: they then change no more by
/// themselves, until their user has them follow again (NFR-USA-1). A page that changes by
/// itself can be stopped by whoever reads it slowly, reads it with a screen reader, or is put
/// off by what moves. There is no cookie for a device whose pages follow, which is how every
/// device begins. This is the only place that reads or writes it. See "Pausing" in
/// docs/live-updates.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is of the device, and of every page on it.</b> The button that pauses is in the frame
/// of every page, so what it does holds for the page that it is pressed on and for the next
/// one: a page that is opened afterwards does not follow behind the back of whoever paused.
/// </para>
/// <para>
/// It is read by the server alone, which writes a paused page without the part that makes a
/// connection. So no script reads it, and it is hidden from scripts as every cookie is. It
/// says nothing of who uses the device, and signing in or out neither sets it nor takes it back.
/// </para>
/// </remarks>
public static class DeviceLive
{
    /// <summary>
    /// The <c>__Host-</c> prefix makes a browser refuse the cookie unless this host set it over
    /// TLS for the whole host, so another site under the same domain cannot plant one.
    /// </summary>
    public const string Name = "__Host-ecnanib-live";

    /// <summary>The name of the field of the form that pauses the pages or has them follow again.</summary>
    public const string Field = "Live";

    /// <summary>What that field says to pause the pages, and what the cookie says of a device whose pages are paused.</summary>
    public const string Paused = "paused";

    /// <summary>What that field says to have the pages follow again.</summary>
    public const string Following = "following";

    /// <summary>How long a browser keeps the choice: as long as the choice of a theme, and no longer than a year.</summary>
    public static readonly TimeSpan Kept = TimeSpan.FromDays(365);

    /// <summary>Whether the pages of the device of a request are paused.</summary>
    public static bool IsPaused(HttpRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);

        return request.Cookies.TryGetValue(Name, out var word) && word == Paused;
    }

    /// <summary>
    /// What the field of the form says: true to pause, false to follow again, and null for
    /// anything else, which changes nothing.
    /// </summary>
    public static bool? OfWord(string? word) => word switch
    {
        Paused => true,
        Following => false,
        _ => null,
    };

    /// <summary>
    /// Pauses the pages of a device, or has them follow again. A device whose pages follow
    /// needs no cookie for that, and its cookie is taken back.
    /// </summary>
    public static void Set(HttpResponse response, bool paused)
    {
        ArgumentNullException.ThrowIfNull(response);

        if (!paused)
        {
            response.Cookies.Delete(Name, Options());

            return;
        }

        var options = Options();
        options.MaxAge = Kept;

        response.Cookies.Append(Name, Paused, options);
    }

    // The same for setting and for clearing: a browser ignores the removal of a cookie with this
    // prefix unless the removal is marked Secure as well.
    private static CookieOptions Options() => new()
    {
        Secure = true,
        HttpOnly = true,

        // Sent when a link from another site opens a page, so that the page is paused from the
        // first, and not with a form that another site posts.
        SameSite = SameSiteMode.Lax,
        Path = "/",

        // It is what the user of the device asked for, and nothing follows them by it.
        IsEssential = true,
    };
}
