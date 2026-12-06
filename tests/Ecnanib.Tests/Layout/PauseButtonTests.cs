using System.Net;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.WebUi;

namespace Ecnanib.Tests.Layout;

/// <summary>
/// A page that changes by itself can be paused by its user, and has them follow again
/// (NFR-USA-1): the button of the strip, in the frame of every page of a user, posts to an
/// endpoint that is no page, and the choice is kept on the device, in a cookie that the server
/// alone reads. These tests hold the endpoint and the cookie: that the button pauses the pages
/// of the device and has them follow again, that a paused page makes no connection, that the
/// choice is of the device and not of the account, that the answer leads back only to a page
/// of this application, and that a cookie which says anything else pauses nothing. See
/// "Pausing" in docs/live-updates.md.
/// </summary>
/// <remarks>
/// That the form is refused without the token of its page is held by
/// <c>RequestForgeryTests</c>. What a page that follows is written with is held by
/// <c>LivePageTests</c>.
/// </remarks>
public partial class PauseButtonTests
{
    private const string Ada = "ada@example.com";

    private const string Cookie = "__Host-ecnanib-live";
    private const string Field = "Live";
    private const string Paused = "paused";
    private const string Following = "following";

    // What the script of the frame says with a request whose answer nobody is shown.
    private const string PartHeader = "X-Ecnanib-Part";

    // A page that every user has, beside the start page.
    private const string OtherPage = "/legal/terms";

    // What a page carries for the part of it that makes a connection.
    private const string Connection = "<!--Blazor:{\"type\":\"server\"";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_button_of_the_strip_pauses_the_pages_of_the_device_and_has_them_follow_again()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // A device begins with pages that follow: the button offers to pause them, and the
        // page makes a connection.
        var before = await client.PageAsync("/");

        Assert.Equal(Paused, OfferedOn(before));
        Assert.Contains(Connection, before);
        Assert.DoesNotContain("data-live=\"paused\"", before);

        using var paused = await PressAsync(client, before, Paused, WebUiModule.AccountPath);

        // The answer leads back to the page that the button was pressed on, by a request that
        // changes nothing.
        Assert.Equal(HttpStatusCode.Redirect, paused.StatusCode);
        Assert.Equal(WebUiModule.AccountPath, paused.Headers.Location?.OriginalString);

        // One cookie, for this site alone, sent only over TLS and hidden from scripts, which
        // the browser keeps for a year: a choice does not end with the browser.
        var saved = Assert.Single(Browser.CookiesSetBy(paused), cookie => cookie.StartsWith($"{Cookie}=", StringComparison.Ordinal));

        Assert.StartsWith($"{Cookie}={Paused}; ", saved);
        Assert.Equal(
            ["httponly", "max-age=31536000", "path=/", "samesite=lax", "secure"],
            saved.Split("; ")[1..].Order(StringComparer.Ordinal));

        // Every page of the device is paused from then on: it makes no connection, says so to
        // the stylesheet, and its button offers to follow again.
        foreach (var path in new[] { "/", OtherPage })
        {
            var page = await client.PageAsync(path);

            Assert.Equal(Following, OfferedOn(page));
            Assert.DoesNotContain(Connection, page);
            Assert.Contains("data-live=\"paused\"", page);
        }

        // Following again takes the cookie back: a device whose pages follow needs none.
        using var following = await PressAsync(client, await client.PageAsync("/"), Following, "/");

        Assert.StartsWith($"{Cookie}=; expires=Thu, 01 Jan 1970", Assert.Single(Browser.CookiesSetBy(following), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal)));

        var after = await client.PageAsync("/");

        Assert.Equal(Paused, OfferedOn(after));
        Assert.Contains(Connection, after);
    }

    [Fact]
    public async Task The_choice_is_of_the_device_and_not_of_the_account()
    {
        using var application = new AccountsApplication();
        using var one = application.CreateClientThatStays();
        using var other = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await one.SignInAsync(Ada);
        await other.SignInAsync(Ada);

        var stored = application.Database.Scalar<long>("SELECT count(*) FROM users");

        using var paused = await PressAsync(one, await one.PageAsync("/"), Paused, "/");

        // The pages of the browser that paused are paused, and those of another browser of the
        // same user follow: nothing of it is stored with the account.
        Assert.Equal(Following, OfferedOn(await one.PageAsync("/")));
        Assert.Equal(Paused, OfferedOn(await other.PageAsync("/")));
        Assert.Contains(Connection, await other.PageAsync("/"));
        Assert.Equal(stored, application.Database.Scalar<long>("SELECT count(*) FROM users"));
    }

    [Theory]
    [InlineData("/account/keys", "/account/keys")]
    [InlineData("/agents?page=2", "/agents?page=2")]
    [InlineData("/", "/")]
    [InlineData("", "/")]
    [InlineData("account", "/")]
    [InlineData("https://elsewhere.example/", "/")]
    [InlineData("//elsewhere.example/", "/")]
    [InlineData("/\\elsewhere.example/", "/")]
    public async Task The_answer_leads_back_only_to_a_page_of_this_application(string returnTo, string led)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // Whatever the form says of where to go back to: an address that is no path of this
        // application leads to the start page, so no form leads a user to another site.
        using var answer = await PressAsync(client, await client.PageAsync("/"), Paused, returnTo);

        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(led, answer.Headers.Location?.OriginalString);
    }

    [Theory]
    [InlineData("stopped")]
    [InlineData("PAUSED")]
    [InlineData("")]
    public async Task A_form_that_says_neither_changes_nothing(string word)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        using var answer = await PressAsync(client, await client.PageAsync("/"), word, "/");

        // The page comes back as it was: no cookie is set, and none is taken back.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
        Assert.Equal(Paused, OfferedOn(await client.PageAsync("/")));
    }

    [Fact]
    public async Task A_script_that_sent_the_form_without_leaving_its_page_is_answered_with_nothing()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var token = Browser.AntiforgeryTokenIn(await client.PageAsync("/"));

        using var content = Form(token, Paused, "/account");
        using var sent = new HttpRequestMessage(HttpMethod.Post, WebUiModule.LivePath) { Content = content };
        sent.Headers.Add(PartHeader, "frame");

        using var answer = await client.SendAsync(sent, Cancellation);

        // The choice is saved as the form would save it, and nobody is shown a page for it.
        Assert.Equal(HttpStatusCode.NoContent, answer.StatusCode);
        Assert.Null(answer.Headers.Location);
        Assert.Contains(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith($"{Cookie}={Paused}; ", StringComparison.Ordinal));
    }

    [Theory]
    [InlineData("following")]
    [InlineData("PAUSED")]
    [InlineData("yes")]
    [InlineData("")]
    public async Task A_cookie_that_says_anything_else_pauses_nothing(string said)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The cookie is read by the server alone, which takes one word of it for a pause.
        using var asked = new HttpRequestMessage(HttpMethod.Get, "/");
        asked.Headers.Add("Cookie", $"{Cookie}={said}");

        using var answer = await client.SendAsync(asked, Cancellation);
        var page = await answer.Content.ReadAsStringAsync(Cancellation);

        Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
        Assert.Equal(Paused, OfferedOn(page));
        Assert.Contains(Connection, page);

        // And one that says it pauses, whoever set it: it is of the device.
        using var again = new HttpRequestMessage(HttpMethod.Get, "/");
        again.Headers.Add("Cookie", $"{Cookie}={Paused}");

        using var paused = await client.SendAsync(again, Cancellation);

        Assert.Equal(Following, OfferedOn(await paused.Content.ReadAsStringAsync(Cancellation)));
    }

    [Fact]
    public async Task A_visitor_has_no_button_and_a_page_of_theirs_makes_no_connection()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();

        // A page of a visitor follows nothing: there is nothing to pause.
        var page = await visitor.PageAsync("/");

        Assert.Null(OfferedOn(page));
        Assert.DoesNotContain(Connection, page);
        Assert.DoesNotContain($"action=\"{WebUiModule.LivePath}\"", page);
    }

    /// <summary>Presses the button of the strip as a browser does: with the token of the page, what the button says, and where to go back to.</summary>
    private static async Task<HttpResponseMessage> PressAsync(HttpClient client, string page, string word, string returnTo)
    {
        using var content = Form(Browser.AntiforgeryTokenIn(page), word, returnTo);

        return await client.PostAsync(WebUiModule.LivePath, content, Cancellation);
    }

    private static FormUrlEncodedContent Form(string token, string word, string returnTo) => new(
    [
        new("__RequestVerificationToken", token),
        new(Field, word),
        new(WebUiModule.ReturnField, returnTo),
    ]);

    /// <summary>What the button of the strip offers on a page: to pause, or to follow again. Null on a page that has none.</summary>
    private static string? OfferedOn(string page) =>
        Offered().Match(page) is { Success: true } button ? button.Groups[1].Value : null;

    [GeneratedRegex("<button[^>]*\\bname=\"Live\" value=\"([a-z]+)\"")]
    private static partial Regex Offered();
}
