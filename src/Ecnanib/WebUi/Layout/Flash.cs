using System.Buffers.Text;
using System.Text;
using System.Text.Json;

namespace Ecnanib.WebUi.Layout;

/// <summary>What a page says once, in a notice that pops up at its foot: how it is to be taken, and its words.</summary>
/// <param name="Tone">How it is to be taken.</param>
/// <param name="Title">What it says, in a few words.</param>
/// <param name="Body">What it adds to that, or null when it adds nothing.</param>
public sealed record FlashNotice(Tone Tone, string Title, string? Body);

/// <summary>
/// What a form leaves for the page that the browser is sent to after it: "Agent saved as a
/// draft", said once, in a notice that pops up at the foot of that page and goes by itself. A
/// form answers with a redirect, so that a reload sends nothing again, and the page that
/// follows is asked for by a request of its own: the words travel to it in a cookie, which the
/// page takes back as it writes them. This is the only place that reads or writes it. See
/// docs/layout.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>It holds words of the application alone,</b> which a text class said, and nothing that
/// its user typed. A browser that sends something else in its place is shown that as text, on
/// its own page and nowhere else: a page writes every word as text (NFR-SEC-4).
/// </para>
/// <para>
/// <b>It is kept for a minute at the most,</b> and is hidden from scripts, as every cookie is.
/// A page that is asked for by the script of a dialog, to show a part of it, leaves it where it
/// is: the page that the browser is shown after that takes it. See overlays.js.
/// </para>
/// </remarks>
internal static class Flash
{
    /// <summary>
    /// The <c>__Host-</c> prefix makes a browser refuse the cookie unless this host set it over
    /// TLS for the whole host, so another site under the same domain cannot plant one.
    /// </summary>
    public const string Name = "__Host-ecnanib-said";

    /// <summary>
    /// The header by which the script of a dialog says that it asks for a page to show a part
    /// of it, and that nobody is shown the page itself.
    /// </summary>
    public const string PartHeader = "X-Ecnanib-Part";

    /// <summary>How long a browser keeps it: the page that follows a form is asked for at once.</summary>
    public static readonly TimeSpan Kept = TimeSpan.FromMinutes(1);

    // More than a notice holds is no notice of this application.
    private const int Longest = 600;

    /// <summary>Leaves a notice for the page that the browser is sent to next.</summary>
    /// <param name="request">The request that a form was sent with.</param>
    /// <param name="tone">How the notice is to be taken.</param>
    /// <param name="title">What it says, in a few words.</param>
    /// <param name="body">What it adds to that, or null.</param>
    public static void Say(HttpContext request, Tone tone, string title, string? body = null)
    {
        ArgumentNullException.ThrowIfNull(request);
        ArgumentException.ThrowIfNullOrWhiteSpace(title);

        var options = Options();
        options.MaxAge = Kept;

        request.Response.Cookies.Append(
            Name,
            Base64Url.EncodeToString(JsonSerializer.SerializeToUtf8Bytes(new Carried((int)tone, title, body))),
            options);
    }

    /// <summary>
    /// Takes the notice that a form left, for the page that is written now, and takes the
    /// cookie back, so that it is said once. Null when none was left, when what the cookie
    /// holds is no notice, and for a page that is asked for to show a part of it.
    /// </summary>
    public static FlashNotice? Take(HttpContext request)
    {
        ArgumentNullException.ThrowIfNull(request);

        if (!request.Request.Cookies.TryGetValue(Name, out var carried) || string.IsNullOrEmpty(carried)
            || request.Request.Headers.ContainsKey(PartHeader))
        {
            return null;
        }

        // Taken back whatever it holds. A page whose answer has begun cannot take it back, and
        // says nothing then: the next page does.
        if (request.Response.HasStarted)
        {
            return null;
        }

        request.Response.Cookies.Delete(Name, Options());

        return Read(carried);
    }

    private static FlashNotice? Read(string carried)
    {
        if (carried.Length > Longest * 4)
        {
            return null;
        }

        try
        {
            var said = JsonSerializer.Deserialize<Carried>(Base64Url.DecodeFromChars(carried));

            return said is { Title.Length: > 0 and <= Longest } && Enum.IsDefined((Tone)said.Tone) && (said.Body?.Length ?? 0) <= Longest
                ? new FlashNotice((Tone)said.Tone, said.Title, string.IsNullOrEmpty(said.Body) ? null : said.Body)
                : null;
        }
        catch (Exception error) when (error is FormatException or JsonException or DecoderFallbackException)
        {
            // Not what this application wrote: nothing is said.
            return null;
        }
    }

    // The same for setting and for clearing: a browser ignores the removal of a cookie with this
    // prefix unless the removal is marked Secure as well.
    private static CookieOptions Options() => new()
    {
        Secure = true,
        HttpOnly = true,

        // Only with a request of this site: it is what a form of this site left for its next page.
        SameSite = SameSiteMode.Strict,
        Path = "/",

        // It is what the page owes whoever sent the form, and nothing follows them by it.
        IsEssential = true,
    };

    // What the cookie holds, with short names: a browser sends it with every request of the minute.
    private sealed record Carried(int Tone, string Title, string? Body);
}
