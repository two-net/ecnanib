using System.Buffers.Text;
using System.Net;
using System.Reflection;
using System.Text;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Logging;
using Ecnanib.WebUi.Layout;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;

namespace Ecnanib.Tests.Layout;

/// <summary>
/// What a form leaves for the page that the browser is sent to after it is said once, in a
/// notice that pops up at the foot of that page (FR-ANI-3): the words travel in a cookie, which
/// the page takes back as it writes them. These tests hold that: that the notice is on the page
/// that follows and on no page after it, that the cookie is of this site alone and short-lived,
/// that a page which is asked for to show a part of it leaves the notice for the page that is
/// shown, and that a cookie which the application did not write says nothing. See
/// docs/layout.md.
/// </summary>
/// <remarks>
/// A notice is left here as a form leaves one: by <c>Flash.Say</c>, which the application keeps
/// to itself, so a handler of the test's own asks for it by its name. What shows a notice in a
/// browser is the script of what opens over a page, which no test of these runs: what is held
/// is what the page is written with.
/// </remarks>
public partial class FlashTests
{
    private const string Cookie = "__Host-ecnanib-said";
    private const string PartHeader = "X-Ecnanib-Part";

    // An address of the test's own, which leaves a notice and sends the browser on, as a form does.
    private const string Leaves = "/leaves-a-notice";

    private const string Title = "Agent saved as a draft";
    private const string Body = "It trades nothing until you start it.";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task What_a_form_leaves_is_said_by_the_page_that_follows_it_and_by_no_page_after_that()
    {
        using var application = Leaving();
        using var client = application.CreateClient();

        // The form answers with a redirect, and the page that the browser is sent to says it.
        var (address, page) = await client.OpenAsync(To(Tone.Good, Title, Body));

        Assert.Equal("/", address);
        Assert.Equal([("good", Title, Body)], NoticesOn(page));

        // It is said once: the page took the cookie back as it wrote the words.
        Assert.Empty(NoticesOn(await client.PageAsync("/")));
        Assert.Empty(NoticesOn(await client.PageAsync("/sign-in")));
    }

    [Theory]
    [InlineData(Tone.Info, "")]
    [InlineData(Tone.Good, "good")]
    [InlineData(Tone.Warning, "warn")]
    [InlineData(Tone.Bad, "bad")]
    public async Task A_notice_says_how_it_is_to_be_taken_and_needs_no_second_sentence(Tone tone, string known)
    {
        using var application = Leaving();
        using var client = application.CreateClient();

        var (_, page) = await client.OpenAsync(To(tone, Title, body: null));

        // By the name that the stylesheet knows the tone by, beside the words that say it
        // themselves. One that only says something has no such name.
        Assert.Equal([(known, Title, (string?)null)], NoticesOn(page));
    }

    [Fact]
    public async Task The_cookie_is_of_this_site_alone_hidden_from_scripts_and_kept_for_a_minute()
    {
        using var application = Leaving();
        using var client = application.CreateClientThatStays();

        using var left = await client.GetAsync(To(Tone.Good, Title, Body), Cancellation);

        Assert.Equal(HttpStatusCode.Redirect, left.StatusCode);

        // For the whole host and for no other, sent only over TLS and only with a request of
        // this site, hidden from scripts, and gone after a minute: the page that follows a form
        // is asked for at once.
        var saved = Assert.Single(Browser.CookiesSetBy(left), cookie => cookie.StartsWith($"{Cookie}=", StringComparison.Ordinal));

        Assert.Equal(
            ["httponly", "max-age=60", "path=/", "samesite=strict", "secure"],
            saved.Split("; ")[1..].Order(StringComparer.Ordinal));

        // It holds the words of the notice, and not as they read: nothing that a person typed
        // is among them, and a page writes them as text.
        Assert.DoesNotContain("saved", saved, StringComparison.OrdinalIgnoreCase);

        // The page that follows takes it back.
        using var followed = await client.GetAsync("/", Cancellation);

        Assert.Contains(Browser.CookiesSetBy(followed), cookie => cookie.StartsWith($"{Cookie}=; expires=Thu, 01 Jan 1970", StringComparison.Ordinal));
        Assert.Single(NoticesOn(await followed.Content.ReadAsStringAsync(Cancellation)));
    }

    [Fact]
    public async Task A_page_that_is_asked_for_to_show_a_part_of_it_leaves_the_notice_for_the_page_that_is_shown()
    {
        using var application = Leaving();
        using var client = application.CreateClientThatStays();

        using var left = await client.GetAsync(To(Tone.Good, Title, Body), Cancellation);

        // The script of a dialog asks for a page and shows a part of it: nobody is shown that
        // page, so it says nothing, and leaves the cookie where it is.
        using var asked = new HttpRequestMessage(HttpMethod.Get, "/sign-in");
        asked.Headers.Add(PartHeader, "dialog");

        using var part = await client.SendAsync(asked, Cancellation);

        Assert.Equal(HttpStatusCode.OK, part.StatusCode);
        Assert.Empty(NoticesOn(await part.Content.ReadAsStringAsync(Cancellation)));
        Assert.DoesNotContain(Browser.CookiesSetBy(part), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));

        // The page that the browser is shown after that says it, once.
        Assert.Equal([("good", Title, Body)], NoticesOn(await client.PageAsync("/")));
        Assert.Empty(NoticesOn(await client.PageAsync("/")));
    }

    [Fact]
    public async Task What_a_notice_says_is_written_as_text()
    {
        using var application = Leaving();
        using var client = application.CreateClient();

        // A browser can send a cookie of its own making in place of the application's: what it
        // holds is shown on its own page, as text, and never as markup (NFR-SEC-4).
        var (_, page) = await client.OpenAsync(To(Tone.Bad, "<script>alert('said')</script>", "<b>bold</b> & more"));

        Assert.DoesNotContain("<script>alert(", page);
        Assert.Contains("&lt;script&gt;alert(", page);
        Assert.Contains("&lt;b&gt;bold&lt;/b&gt; &amp; more", page);
    }

    [Theory]
    [InlineData("not-a-notice")]
    [InlineData("%%%")]
    [InlineData("")]
    [InlineData("json:null")]
    [InlineData("json:{}")]
    [InlineData("json:[1,2,3]")]
    [InlineData("json:{\"Tone\":1,\"Title\":\"\",\"Body\":\"MARKER of the test\"}")]
    [InlineData("json:{\"Tone\":99,\"Title\":\"MARKER of the test\",\"Body\":null}")]
    [InlineData("json:{\"Tone\":\"Good\",\"Title\":\"MARKER of the test\"}")]
    [InlineData("json:MARKER of the test")]
    [InlineData("long-title")]
    [InlineData("long-body")]
    [InlineData("long-cookie")]
    public async Task A_cookie_that_the_application_did_not_write_says_nothing_and_is_taken_back(string held)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        // What is no notice of this application: no text that reads as one, a notice without
        // words, one with a tone that there is none of, and one that is longer than a notice is.
        var carried = held switch
        {
            "long-title" => Carried($"{{\"Tone\":1,\"Title\":\"MARKER {new string('x', 600)}\",\"Body\":null}}"),
            "long-body" => Carried($"{{\"Tone\":1,\"Title\":\"MARKER\",\"Body\":\"{new string('x', 601)}\"}}"),
            "long-cookie" => Carried($"{{\"Tone\":1,\"Title\":\"MARKER\",\"Body\":\"short\",\"More\":\"{new string('x', 2400)}\"}}"),
            _ when held.StartsWith("json:", StringComparison.Ordinal) => Carried(held[5..]),
            _ => held,
        };

        using var asked = new HttpRequestMessage(HttpMethod.Get, "/");
        asked.Headers.Add("Cookie", $"{Cookie}={carried}");

        using var answer = await client.SendAsync(asked, Cancellation);
        var page = await answer.Content.ReadAsStringAsync(Cancellation);

        // The page is there, says nothing, and writes nothing of what the cookie held.
        Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
        Assert.Empty(NoticesOn(page));
        Assert.DoesNotContain("MARKER", page);

        // And the cookie is taken back whatever it holds, so the next page is not sent it
        // again. One that holds nothing at all is none.
        if (carried.Length > 0)
        {
            Assert.Contains(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith($"{Cookie}=; expires=Thu, 01 Jan 1970", StringComparison.Ordinal));
        }
    }

    /// <summary>The application with an address that leaves the notice which its query names, and sends the browser to the start page.</summary>
    private static AccountsApplication Leaving() => new(host: host => host.HandleAtTheEnd(request =>
    {
        if (!request.Request.Path.StartsWithSegments(Leaves))
        {
            return Task.FromResult(false);
        }

        var query = request.Request.Query;

        Say.Invoke(null, [request, Enum.Parse<Tone>(query["tone"].ToString()), query["title"].ToString(), query.ContainsKey("body") ? query["body"].ToString() : null]);
        request.Response.Redirect("/");

        return Task.FromResult(true);
    }));

    /// <summary>The address that leaves a notice.</summary>
    private static string To(Tone tone, string title, string? body) =>
        $"{Leaves}?tone={tone}&title={Uri.EscapeDataString(title)}" + (body is null ? string.Empty : $"&body={Uri.EscapeDataString(body)}");

    /// <summary>What a cookie carries for a text, as the application carries a notice: the text in the letters that an address may hold.</summary>
    private static string Carried(string text) => Base64Url.EncodeToString(Encoding.UTF8.GetBytes(text));

    /// <summary>
    /// The notices that the frame of a page wrote for the script to show, each with the name
    /// that the stylesheet knows its tone by, what it says, and what it adds to that. What the
    /// bar of a user holds of their notifications is not among them: these are pages of a visitor.
    /// </summary>
    private static List<(string Tone, string Title, string? Body)> NoticesOn(string page) =>
    [
        .. Notice().Matches(page).Select(notice => (
            notice.Groups["tone"].Value.Trim(),
            WebUtility.HtmlDecode(notice.Groups["title"].Value),
            notice.Groups["body"].Success ? WebUtility.HtmlDecode(notice.Groups["body"].Value) : null)),
    ];

    // What leaves a notice, which the application keeps to itself: Flash.Say.
    private static readonly MethodInfo Say =
        typeof(Program).Assembly.GetType("Ecnanib.WebUi.Layout.Flash", throwOnError: true)!
            .GetMethod("Say", BindingFlags.Public | BindingFlags.Static, [typeof(HttpContext), typeof(Tone), typeof(string), typeof(string)])
        ?? throw new InvalidOperationException("The application has nothing that leaves a notice any more: Flash.Say.");

    [GeneratedRegex(
        "<div class=\"toast(?<tone>[^\"]*)\" data-toast=\"[^\"]+\">\\s*<i class=\"ti\">.*?</i>\\s*<b>(?<title>.*?)</b>(?:\\s*<span>(?<body>.*?)</span>)?\\s*</div>",
        RegexOptions.Singleline)]
    private static partial Regex Notice();
}
