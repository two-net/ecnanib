using Ecnanib.Accounts;
using Ecnanib.Shared;

namespace Ecnanib.WebUi.Pages;

/// <summary>
/// The cookie that says which mode the user of a device last chose, Demo or Live: the dashboard
/// and the experience screen open in it the next time that they are asked for at an address
/// which says no mode. A device that has chosen none has no cookie, and they open in Live. This
/// is the only place that reads or writes it. See "One mode for each page" in
/// docs/dashboard.md, and "The experience screen" in docs/experience.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It is of the device, and of both screens.</b> It is what was last looked at there, as the
/// pause of the pages is of the device, and it is not stored with the account. Whoever chose
/// Live on the dashboard finds the experience screen in Live, and the other way round. It says
/// nothing of who uses the device, and signing in or out neither sets it nor takes it back.
/// </para>
/// <para>
/// It is read by the server alone, which writes the page of the mode that it says. So no script
/// reads it, and it is hidden from scripts as every cookie is. It chooses which of the two
/// modes a screen opens in, and nothing else: each page says its mode itself, and nothing of
/// one mode is ever on the page of the other (FR-BIN-11).
/// </para>
/// </remarks>
internal static class DeviceMode
{
    /// <summary>
    /// The <c>__Host-</c> prefix makes a browser refuse the cookie unless this host set it over
    /// TLS for the whole host, so another site under the same domain cannot plant one.
    /// </summary>
    public const string Name = "__Host-ecnanib-mode";

    /// <summary>The mode of a device that has chosen none.</summary>
    public const TradingMode Usual = TradingMode.Live;

    /// <summary>What the cookie says for Demo.</summary>
    public const string Demo = "demo";

    /// <summary>What the cookie says for Live.</summary>
    public const string Live = "live";

    /// <summary>
    /// How long a browser keeps the choice. It is kept when the browser closes, as a choice is,
    /// and is a year old at the most: choosing again starts the year anew.
    /// </summary>
    public static readonly TimeSpan Kept = TimeSpan.FromDays(365);

    /// <summary>
    /// The mode that the user of the device of a request last chose. A device that chose none,
    /// or whose cookie says anything but a mode, has the usual one.
    /// </summary>
    public static TradingMode Of(HttpRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);

        return request.Cookies.TryGetValue(Name, out var word)
            ? word switch
            {
                Demo => TradingMode.Demo,
                Live => TradingMode.Live,
                _ => Usual,
            }
            : Usual;
    }

    /// <summary>
    /// Takes a request for a page at an address that says a mode as the choice of that mode,
    /// and keeps it on the device. Asking is choosing: a link of the choice of a screen, a link
    /// that carries the mode of its page along, and an address that was kept.
    /// </summary>
    /// <remarks>
    /// Only what its user asked for is a choice. A page that asks for itself again chooses
    /// nothing, or a dashboard that is left open in one window would take back what its user
    /// chose in another: see <see cref="SignedInUser.AskedAgain"/>. Neither does a form that is
    /// posted to the address of its page: what it answers is what was asked of it.
    /// </remarks>
    /// <param name="request">The request for the page.</param>
    /// <param name="mode">The mode that its address says.</param>
    public static void Choose(HttpContext request, TradingMode mode)
    {
        ArgumentNullException.ThrowIfNull(request);

        if (!HttpMethods.IsGet(request.Request.Method) || SignedInUser.AskedAgain(request))
        {
            return;
        }

        request.Response.Cookies.Append(Name, mode == TradingMode.Live ? Live : Demo, new CookieOptions
        {
            Secure = true,
            HttpOnly = true,

            // Sent when a link from another site opens a screen, so that the page is of the
            // mode that was chosen from the first.
            SameSite = SameSiteMode.Lax,
            Path = "/",
            MaxAge = Kept,

            // It is what the user of the device chose, and nothing follows them by it.
            IsEssential = true,
        });
    }
}
