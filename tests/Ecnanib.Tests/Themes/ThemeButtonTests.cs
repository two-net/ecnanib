using System.Net;
using System.Text.RegularExpressions;
using Ecnanib.Tests.Accounts;
using Ecnanib.WebUi;

namespace Ecnanib.Tests.Themes;

/// <summary>
/// The user can choose Dark, Light, or System (FR-THM-1) with the button of the bar, which is
/// in the frame of every page: it posts to an endpoint that is no page, which saves the theme
/// to the account of a user and on the device of a visitor (FR-THM-3) and answers with the page
/// that the button was pressed on. These tests hold the button and its endpoint: that it goes
/// round the three themes, that the choice is saved where it belongs and every page is written
/// in it, that a form which names no theme saves nothing, that the answer leads back only to a
/// page of this application, and that a script which sent the form is answered with nothing.
/// See "The button of the bar" in docs/themes.md.
/// </summary>
/// <remarks>
/// That the form is refused without the token of its page is held by
/// <c>RequestForgeryTests</c>, and the two pages that offer the same choice by
/// <see cref="ThemePageTests"/>.
/// </remarks>
public partial class ThemeButtonTests
{
    private const string Ada = "ada@example.com";

    private const string Cookie = "__Host-ecnanib-theme";
    private const string Field = "Theme";

    // What the script of the frame says with a request whose answer nobody is shown.
    private const string PartHeader = "X-Ecnanib-Part";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_button_goes_round_the_themes_and_saves_the_choice_of_a_visitor_on_the_device()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        using var another = application.CreateClientThatStays();

        // A device begins as it is set: the page says no theme, and the button offers light.
        var before = await client.PageAsync("/");

        Assert.Null(ThemeOf(before));
        Assert.Equal(("system", "light"), ButtonOn(before));

        using var light = await PressAsync(client, before, "light", "/sign-in");

        // The answer leads back to the page that the button was pressed on, with one cookie,
        // for this site alone, sent only over TLS and hidden from scripts, kept for a year.
        Assert.Equal(HttpStatusCode.Redirect, light.StatusCode);
        Assert.Equal("/sign-in", light.Headers.Location?.OriginalString);

        var saved = Assert.Single(Browser.CookiesSetBy(light), cookie => cookie.StartsWith($"{Cookie}=", StringComparison.Ordinal));

        Assert.StartsWith($"{Cookie}=light; ", saved);
        Assert.Equal(
            ["httponly", "max-age=31536000", "path=/", "samesite=lax", "secure"],
            saved.Split("; ")[1..].Order(StringComparer.Ordinal));

        // Every page of that browser is light from then on, and the button offers dark.
        var lit = await client.PageAsync("/sign-in");

        Assert.Equal("light", ThemeOf(lit));
        Assert.Equal(("light", "dark"), ButtonOn(lit));

        using var dark = await PressAsync(client, lit, "dark", "/");
        var darkened = await client.PageAsync("/");

        Assert.Equal("dark", ThemeOf(darkened));
        Assert.Equal(("dark", "system"), ButtonOn(darkened));

        // Round again: a device that looks as it is set needs no cookie, and its cookie is taken back.
        using var system = await PressAsync(client, darkened, "system", "/");

        Assert.StartsWith($"{Cookie}=; expires=Thu, 01 Jan 1970", Assert.Single(Browser.CookiesSetBy(system), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal)));
        Assert.Null(ThemeOf(await client.PageAsync("/")));

        // Nothing is stored about a visitor, and another browser is as it was.
        Assert.Equal(0L, application.Database.Scalar<long>("SELECT count(*) FROM users"));
        Assert.Null(ThemeOf(await another.PageAsync("/")));
    }

    [Fact]
    public async Task The_choice_of_a_user_is_saved_to_their_account_and_not_on_the_device()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        using var another = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await another.SignInAsync(Ada);

        using var answer = await PressAsync(client, await client.PageAsync("/"), "dark", "/");

        // In the row of the account, and in no cookie: so it holds on every device that the
        // user signs in on, from the next page on.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal("Dark", application.Database.Scalar<string>($"SELECT theme FROM users WHERE email = '{Ada}'"));
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
        Assert.Equal("dark", ThemeOf(await client.PageAsync("/")));
        Assert.Equal("dark", ThemeOf(await another.PageAsync("/")));
    }

    [Theory]
    [InlineData("sepia")]
    [InlineData("DARK")]
    [InlineData("")]
    public async Task A_form_that_names_no_theme_saves_nothing(string word)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        using var answer = await PressAsync(client, await client.PageAsync("/"), word, "/");

        // The page comes back as it was.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
        Assert.Null(ThemeOf(await client.PageAsync("/")));
    }

    [Theory]
    [InlineData("/legal/terms", "/legal/terms")]
    [InlineData("/sign-in?returnUrl=%2Fagents", "/sign-in?returnUrl=%2Fagents")]
    [InlineData("", "/")]
    [InlineData("sign-in", "/")]
    [InlineData("https://elsewhere.example/", "/")]
    [InlineData("//elsewhere.example/", "/")]
    [InlineData("/\\elsewhere.example/", "/")]
    public async Task The_answer_leads_back_only_to_a_page_of_this_application(string returnTo, string led)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        // Whatever the form says of where to go back to: an address that is no path of this
        // application leads to the start page, so no form leads a visitor to another site.
        using var answer = await PressAsync(client, await client.PageAsync("/"), "dark", returnTo);

        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(led, answer.Headers.Location?.OriginalString);
    }

    [Fact]
    public async Task A_script_that_sent_the_form_without_leaving_its_page_is_answered_with_nothing()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        using var content = Form(Browser.AntiforgeryTokenIn(await client.PageAsync("/")), "dark", "/sign-in");
        using var sent = new HttpRequestMessage(HttpMethod.Post, WebUiModule.ThemePath) { Content = content };
        sent.Headers.Add(PartHeader, "frame");

        using var answer = await client.SendAsync(sent, Cancellation);

        // The theme is saved as the form would save it, and nobody is shown a page for it: the
        // script has written the theme on the page that it is on.
        Assert.Equal(HttpStatusCode.NoContent, answer.StatusCode);
        Assert.Null(answer.Headers.Location);
        Assert.Contains(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith($"{Cookie}=dark; ", StringComparison.Ordinal));
        Assert.Equal("dark", ThemeOf(await client.PageAsync("/")));
    }

    /// <summary>Presses the button of the bar as a browser does: with the token of the page, the theme that the button names, and where to go back to.</summary>
    private static async Task<HttpResponseMessage> PressAsync(HttpClient client, string page, string theme, string returnTo)
    {
        using var content = Form(Browser.AntiforgeryTokenIn(page), theme, returnTo);

        return await client.PostAsync(WebUiModule.ThemePath, content, Cancellation);
    }

    private static FormUrlEncodedContent Form(string token, string theme, string returnTo) => new(
    [
        new("__RequestVerificationToken", token),
        new(Field, theme),
        new(WebUiModule.ReturnField, returnTo),
    ]);

    /// <summary>The theme that a page says on its first element, or null for a page that looks as its device is set.</summary>
    private static string? ThemeOf(string page)
    {
        var root = Root().Match(page);

        Assert.True(root.Success, "The page has no first element.");

        return Said().Match(root.Value) is { Success: true } said ? said.Groups[1].Value : null;
    }

    /// <summary>The button of the bar on a page: the theme that the page is in now, and the one that pressing it names.</summary>
    private static (string Now, string Next) ButtonOn(string page)
    {
        var button = Button().Match(page);

        Assert.True(button.Success, "The page has no button that changes the theme.");

        return (button.Groups["now"].Value, button.Groups["next"].Value);
    }

    [GeneratedRegex("<html\\b[^>]*>")]
    private static partial Regex Root();

    [GeneratedRegex("\\sdata-theme=\"([a-z]+)\"")]
    private static partial Regex Said();

    [GeneratedRegex("<button[^>]*\\bname=\"Theme\" value=\"(?<next>[a-z]+)\"[^>]*\\bdata-now=\"(?<now>[a-z]+)\"")]
    private static partial Regex Button();
}
