using System.Net;
using System.Text.Json;
using System.Text.RegularExpressions;
using Ecnanib.Accounts;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Persistence;
using Ecnanib.WebUi;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Migrations;

namespace Ecnanib.Tests.Themes;

/// <summary>
/// The user can choose Dark, Light, or System, and System is the default for new users and for
/// visitors (FR-THM-1). The choice is saved to the account of a user and applied on every device
/// that they sign in on, and for a visitor it is saved on the device (FR-THM-3). The server
/// writes the theme into every page that it answers with, ahead of the stylesheets, so the page
/// is in its theme before the first paint (FR-THM-4). See docs/themes.md.
/// </summary>
/// <remarks>
/// <para>
/// None of these tests drives a browser. What is held here is what a browser is sent: the first element of
/// a page, the cookie of a device, and the row of an account. That a page which says nothing
/// follows the device, and changes with it, is the stylesheet's: see <see cref="ThemeStyleTests"/>.
/// </para>
/// <para>
/// A theme is chosen with a button: the three among the preferences, the three on the page of
/// a visitor, and the one of the bar, which is on every page. Each is a button of a form that
/// names the theme and is sent to one address, <see cref="WebUiModule.ThemePath"/>, which saves
/// it and leads back to the page that the button is on.
/// </para>
/// </remarks>
public partial class ThemePageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string OfAccount = WebUiModule.AppearancePath;
    private const string OfDevice = WebUiModule.DeviceAppearancePath;
    private const string Saves = WebUiModule.ThemePath;
    private const string Field = "Theme";
    private const string Back = WebUiModule.ReturnField;

    private const string Cookie = "__Host-ecnanib-theme";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public void The_themes_are_dark_light_and_system_and_are_stored_by_these_names()
    {
        // A member is stored by its name, so a member that is renamed needs a migration.
        Assert.Equal(["System", "Dark", "Light"], Enum.GetNames<Theme>());

        // The one of a new user, and of a visitor, is the one that nothing needs to say.
        Assert.Equal(Theme.System, default(Theme));
    }

    [Fact]
    public async Task A_visitor_who_chose_nothing_is_shown_the_pages_as_their_device_is_set()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        using var answer = await client.GetAsync("/", Cancellation);
        var page = await answer.Content.ReadAsStringAsync(Cancellation);

        // The page names no theme, and says that it may be either: the stylesheet follows the device.
        Assert.Equal("<html lang=\"en\">", RootOf(page));
        Assert.Equal("light dark", ColorSchemeOf(page));

        // Nothing is saved on the device for it: the one cookie of the answer is the
        // framework's, for the token against request forgery.
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
    }

    [Fact]
    public async Task A_new_user_has_the_theme_of_their_device()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        Assert.Equal("System", ThemeOf(application, Ada));

        var page = await client.PageAsync(OfAccount);

        Assert.Equal("<html lang=\"en\">", RootOf(page));
        Assert.Equal("light dark", ColorSchemeOf(page));
        Assert.Equal("system", ChosenOn(page));
    }

    [Fact]
    public async Task An_account_from_before_the_themes_has_the_theme_of_its_device()
    {
        // A database of the version before, in which an account has no theme.
        var database = PostgresServer.CreateDatabase();
        using (var before = database.Context())
        {
            before.GetService<IMigrator>().Migrate("20261124071900_AddEquitySignal");
        }

        database.Execute(
            $"""
            INSERT INTO users (id, email, password_hash, registered_at, email_verification_sets_password, two_factor_failed_codes)
            VALUES ('{Guid.CreateVersion7()}', '{Ada}', 'not-a-hash', now(), FALSE, 0)
            """);

        // Starting this version migrates the database.
        using var application = new AccountsApplication(database: database);
        _ = application.Registration;

        Assert.Equal("System", ThemeOf(application, Ada));
    }

    [Fact]
    public async Task A_user_chooses_a_theme_and_every_page_is_written_in_it()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The appearance among the preferences offers the three, each a button with its name,
        // and says under them what the one that is chosen means.
        var before = await client.PageAsync(OfAccount);
        Assert.Contains("<title>Appearance</title>", before);
        Assert.Contains("<h2>Theme</h2>", before);
        Assert.Equal([("system", "System"), ("light", "Light"), ("dark", "Dark")], NamedChoicesOn(before));
        Assert.Equal("system", ChosenOn(before));
        Assert.Equal("System follows your device and switches with it.", SaidOn(before));
        Assert.Contains("on every device you sign in on.", before);

        // What the device is set to is the device's to say: the page holds the sentence of
        // either, and shows neither until the script of the frame has asked the device.
        Assert.Contains("<span data-case=\"system-dark\" hidden>System follows your device and switches with it. Right now that is dark.</span>", before);
        Assert.Contains("<span data-case=\"system-light\" hidden>System follows your device and switches with it. Right now that is light.</span>", before);

        var (path, after) = await ChooseAsync(client, OfAccount, "dark");

        // The page that comes back is the page of the appearance, in the theme that was chosen.
        Assert.Equal(OfAccount, path);
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(after));
        Assert.Equal("dark", ColorSchemeOf(after));
        Assert.Equal("dark", ChosenOn(after));
        Assert.Equal("Always dark on every device you sign in on. Your choice is saved.", SaidOn(after));

        // It is saved to the account, by the name of the theme.
        Assert.Equal("Dark", ThemeOf(application, Ada));

        // Every page is written in it from then on: a page of the user, the start page, a legal
        // document, and the page of an address that has none.
        foreach (var address in new[] { "/", WebUiModule.DashboardPath, "/account", "/legal/terms" })
        {
            Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(await client.PageAsync(address)));
        }

        var (_, missing) = await client.OpenAsync("/no-such-page");
        Assert.Contains("Page not found", missing);
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(missing));

        // Light, and back to the device.
        (_, after) = await ChooseAsync(client, OfAccount, "light");
        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(after));
        Assert.Equal("light", ColorSchemeOf(after));
        Assert.Equal("Always light on every device you sign in on. Your choice is saved.", SaidOn(after));
        Assert.Equal("Light", ThemeOf(application, Ada));

        (_, after) = await ChooseAsync(client, OfAccount, "system");
        Assert.Equal("<html lang=\"en\">", RootOf(after));
        Assert.Equal("light dark", ColorSchemeOf(after));
        Assert.Equal("system", ChosenOn(after));
        Assert.Equal("System", ThemeOf(application, Ada));
    }

    [Fact]
    public async Task The_theme_is_in_a_page_ahead_of_its_stylesheets_and_no_script_puts_it_there()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await ChooseAsync(client, OfAccount, "dark");

        var page = await client.PageAsync(WebUiModule.DashboardPath);

        // The first element says the theme, and the browser is told which colours the page may
        // have, before the first stylesheet is named: nothing is painted in the other theme
        // while a stylesheet is on its way.
        var root = Root().Match(page);
        var scheme = ColorScheme().Match(page);
        var stylesheet = page.IndexOf("<link rel=\"stylesheet\"", StringComparison.Ordinal);

        Assert.True(root.Success && scheme.Success && stylesheet > 0);
        Assert.True(root.Index < scheme.Index && scheme.Index < stylesheet);

        // And no script is ahead of them, which could have put it there after the fact.
        Assert.DoesNotContain("<script", page[..stylesheet]);
    }

    [Fact]
    public async Task The_theme_of_an_account_holds_on_every_device_that_its_user_signs_in_on()
    {
        using var application = new AccountsApplication();
        using var desk = application.CreateClient();
        using var phone = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);

        await desk.SignInAsync(Ada);
        await ChooseAsync(desk, OfAccount, "dark");

        // The first page that another browser is shown after signing in is in it.
        var (path, start) = await phone.SignInAsync(Ada);

        Assert.Equal("/", path);
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(start));

        // A change on one device is on the other with its next page.
        await ChooseAsync(phone, OfAccount, "light");

        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(await desk.PageAsync(WebUiModule.DashboardPath)));

        // Also for a page that asks for itself again without leaving the page that it is.
        await ChooseAsync(phone, OfAccount, "dark");

        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(await desk.AskAgainAsync(WebUiModule.DashboardPath)));
    }

    [Fact]
    public async Task The_choice_of_a_user_is_saved_to_the_account_and_not_on_the_device()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(await client.PageAsync(OfAccount)), "dark", OfAccount);

        // The answer leads back to the page, by a request that changes nothing.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(OfAccount, new Uri(client.BaseAddress!, answer.Headers.Location!).AbsolutePath);

        Assert.Equal("Dark", ThemeOf(application, Ada));
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));

        // The profile says what is stored, and leads to where it is chosen.
        var account = await client.PageAsync("/account");
        Assert.Contains("Theme: Dark. Your choice is stored with your account, and is in a download.", account);
        Assert.Matches($"<a [^>]*href=\"{OfAccount}\"[^>]*>Choose how the pages look</a>", account);

        // And it is in the download of what is stored about the user.
        var export = JsonDocument.Parse(await client.PageAsync(WebUiModule.ExportPath)).RootElement;
        Assert.Equal("Dark", export.GetProperty("account").GetProperty("theme").GetString());
    }

    [Fact]
    public async Task The_choice_of_one_user_is_not_the_choice_of_another()
    {
        using var application = new AccountsApplication();
        using var ada = application.CreateClient();
        using var grace = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await application.RegisterVerifiedAsync(Grace);
        await ada.SignInAsync(Ada);
        await grace.SignInAsync(Grace);

        // The form names no user: the choice is of whoever is signed in.
        await ChooseAsync(ada, OfAccount, "dark");

        Assert.Equal("Dark", ThemeOf(application, Ada));
        Assert.Equal("System", ThemeOf(application, Grace));
        Assert.Equal("<html lang=\"en\">", RootOf(await grace.PageAsync(OfAccount)));
    }

    [Fact]
    public async Task A_visitor_chooses_a_theme_on_a_page_of_their_own_and_it_is_saved_on_the_device()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        using var another = application.CreateClient();

        // The page needs nobody to be signed in, and offers the same three.
        var before = await client.PageAsync(OfDevice);
        Assert.Contains("<h1>Appearance</h1>", before);
        Assert.Equal([("system", "System"), ("light", "Light"), ("dark", "Dark")], NamedChoicesOn(before));
        Assert.Equal("system", ChosenOn(before));
        Assert.Contains("Your choice is saved on this device, in this browser.", before);

        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(before), "dark", OfDevice);

        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(OfDevice, new Uri(client.BaseAddress!, answer.Headers.Location!).AbsolutePath);

        // One cookie, for this site alone, sent only over TLS and hidden from scripts, which
        // the browser keeps for a year: a choice does not end with the browser.
        var saved = Assert.Single(Browser.CookiesSetBy(answer));
        Assert.StartsWith($"{Cookie}=dark; ", saved);
        Assert.Equal(
            ["httponly", "max-age=31536000", "path=/", "samesite=lax", "secure"],
            saved.Split("; ")[1..].Order(StringComparer.Ordinal));

        // The pages of that browser are in the theme from then on, and those of another are not.
        var after = await client.PageAsync(OfDevice);
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(after));
        Assert.Equal("dark", ColorSchemeOf(after));
        Assert.Equal("dark", ChosenOn(after));
        Assert.Equal("Always dark in this browser. Your choice is saved.", SaidOn(after));
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(await client.PageAsync("/")));
        Assert.Equal("<html lang=\"en\">", RootOf(await another.PageAsync("/")));

        // Nothing is stored about a visitor.
        Assert.Equal(0L, application.Database.Scalar<long>("SELECT count(*) FROM users"));

        // A device that is to look as it is set needs no cookie, and its cookie is taken back.
        using var back = await SendAsync(client, Browser.AntiforgeryTokenIn(after), "system", OfDevice);

        Assert.StartsWith($"{Cookie}=; expires=Thu, 01 Jan 1970", Assert.Single(Browser.CookiesSetBy(back)));
        Assert.Equal("<html lang=\"en\">", RootOf(await client.PageAsync("/")));
    }

    [Theory]
    [InlineData("sepia")]
    [InlineData("Dark")]
    [InlineData("dark\"><script>")]
    [InlineData("")]
    public async Task A_cookie_that_names_no_theme_is_no_choice(string value)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();

        using var request = new HttpRequestMessage(HttpMethod.Get, "/");
        request.Headers.TryAddWithoutValidation("Cookie", $"{Cookie}={value}");

        using var answer = await client.SendAsync(request, Cancellation);
        var page = await answer.Content.ReadAsStringAsync(Cancellation);

        // What a cookie says is written into no page: the page is as the device is set.
        Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
        Assert.Equal("<html lang=\"en\">", RootOf(page));
        Assert.Equal("light dark", ColorSchemeOf(page));
    }

    [Fact]
    public async Task The_theme_of_an_account_counts_while_its_user_is_signed_in_and_the_one_of_the_device_otherwise()
    {
        using var application = new AccountsApplication();
        using var desk = application.CreateClient();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);

        // The account is dark, and this device is light.
        await desk.SignInAsync(Ada);
        await ChooseAsync(desk, OfAccount, "dark");
        await ChooseAsync(client, OfDevice, "light");

        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(await client.PageAsync(SessionAuthentication.SignInPath)));

        var (_, start) = await client.SignInAsync(Ada);
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(start));

        // A user who opens the page of a visitor is sent to the one among the settings: the
        // choice that counts for them is the one of their account.
        Assert.Equal(OfAccount, (await client.OpenAsync(OfDevice)).Address);

        // Signed out, the device has its own choice again, which signing in did not touch.
        var (_, signedOut) = await client.SignOutAsync();
        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(signedOut));
        Assert.Equal("Dark", ThemeOf(application, Ada));
    }

    [Fact]
    public async Task A_form_that_names_no_theme_saves_nothing()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClientThatStays();
        using var user = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);
        await ChooseAsync(user, OfAccount, "dark");

        foreach (var word in new[] { "sepia", "Dark", "1", null })
        {
            // The page of a user comes back as it was: nothing is saved, and it is led back to.
            using (var answer = await SendAsync(user, Browser.AntiforgeryTokenIn(await user.PageAsync(OfAccount)), word, OfAccount))
            {
                Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
                Assert.Equal(OfAccount, new Uri(user.BaseAddress!, answer.Headers.Location!).AbsolutePath);
            }

            Assert.Equal("dark", ChosenOn(await user.PageAsync(OfAccount)));
            Assert.Equal("Dark", ThemeOf(application, Ada));

            // And so does the page of a visitor, whose device is sent no cookie for it.
            using var ofVisitor = await SendAsync(visitor, Browser.AntiforgeryTokenIn(await visitor.PageAsync(OfDevice)), word, OfDevice);

            Assert.Equal(HttpStatusCode.Redirect, ofVisitor.StatusCode);
            Assert.DoesNotContain(Browser.CookiesSetBy(ofVisitor), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
            Assert.Equal("system", ChosenOn(await visitor.PageAsync(OfDevice)));
        }
    }

    [Fact]
    public async Task A_form_without_the_token_of_its_page_is_refused()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClientThatStays();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        // A form that another site posts for a user has no token of a page of this browser.
        using var ofAccount = await SendAsync(user, "not-the-token", "dark", OfAccount);

        Assert.Equal(HttpStatusCode.BadRequest, ofAccount.StatusCode);
        Assert.Equal("System", ThemeOf(application, Ada));

        // And the device of a visitor is sent no cookie by one.
        await visitor.PageAsync(OfDevice);
        using var ofDevice = await SendAsync(visitor, "not-the-token", "dark", OfDevice);

        Assert.Equal(HttpStatusCode.BadRequest, ofDevice.StatusCode);
        Assert.DoesNotContain(Browser.CookiesSetBy(ofDevice), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));
        Assert.Equal("<html lang=\"en\">", RootOf(await visitor.PageAsync("/")));
    }

    [Fact]
    public async Task The_bar_of_every_page_changes_the_theme_and_the_preferences_lead_a_user_to_the_appearance()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        // A visitor: the button of the bar is on every page, a form of its own that is sent to
        // the address of the theme and leads back to the page that it is on.
        foreach (var address in new[] { "/", SessionAuthentication.SignInPath, OfDevice })
        {
            var shown = await visitor.PageAsync(address);
            var button = Assert.Single(BarButton().Matches(shown));

            Assert.Equal("light", button.Groups[1].Value);
            Assert.Contains($"<input type=\"hidden\" name=\"{Back}\" value=\"{address}\" />", shown);
        }

        // A visitor who asks for the page among the preferences is sent to sign in, as on every
        // page of the preferences.
        Assert.Equal(
            SessionAuthentication.PageWith(SessionAuthentication.SignInPath, OfAccount),
            (await visitor.OpenAsync(OfAccount)).Address);

        // A user: nothing leads to the page of a visitor, and the sections of the preferences
        // lead to the appearance.
        var page = await user.PageAsync("/account");

        Assert.DoesNotContain($"href=\"{OfDevice}\"", page);
        Assert.Contains($"<a href=\"{OfAccount}\">Appearance</a>", page);
        Assert.Contains($"<a href=\"{OfAccount}\" aria-current=\"page\">Appearance</a>", await user.PageAsync(OfAccount));
    }

    [Fact]
    public async Task The_address_of_the_theme_saves_to_the_account_of_a_user_from_any_page()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The button of the bar, on a page that has nothing to do with the appearance.
        var page = await client.PageAsync(WebUiModule.DashboardPath);
        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(page), "dark", WebUiModule.DashboardPath);

        // Saved to the account, and not on the device, and the browser is led back to that page.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(WebUiModule.DashboardPath, answer.Headers.Location!.OriginalString);
        Assert.Equal("Dark", ThemeOf(application, Ada));
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.StartsWith(Cookie, StringComparison.Ordinal));

        // The button names the theme after the one that the pages are in: dark, then as the device is set.
        var after = await client.PageAsync(WebUiModule.DashboardPath);

        Assert.Equal("<html lang=\"en\" data-theme=\"dark\">", RootOf(after));
        Assert.Equal("system", Assert.Single(BarButton().Matches(after)).Groups[1].Value);
    }

    [Fact]
    public async Task The_address_of_the_theme_saves_on_the_device_of_a_visitor_and_stores_nothing()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        var page = await client.PageAsync("/");
        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(page), "light", "/");

        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal("/", answer.Headers.Location!.OriginalString);
        Assert.StartsWith($"{Cookie}=light; ", Assert.Single(Browser.CookiesSetBy(answer)));
        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(await client.PageAsync("/")));
        Assert.Equal(0L, application.Database.Scalar<long>("SELECT count(*) FROM users"));
    }

    [Theory]
    [InlineData("/usage?period=30", "/usage?period=30")]
    [InlineData("/account/appearance", "/account/appearance")]
    [InlineData("https://evil.example/", "/")]
    [InlineData("//evil.example/", "/")]
    [InlineData("/\\evil.example/", "/")]
    [InlineData("evil.example", "/")]
    [InlineData("/", "/")]
    [InlineData("", "/")]
    [InlineData(null, "/")]
    public async Task The_address_of_the_theme_leads_back_to_a_page_of_this_application_and_nowhere_else(string? asked, string led)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        var page = await client.PageAsync("/");
        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(page), "dark", asked);

        // Whatever the form says of where to go: the theme is saved, and the answer leads to a
        // path of this application, or to the start page.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(led, answer.Headers.Location!.OriginalString);
        Assert.StartsWith($"{Cookie}=dark; ", Assert.Single(Browser.CookiesSetBy(answer)));
    }

    [Fact]
    public async Task A_script_that_sends_the_theme_without_leaving_its_page_is_answered_with_nothing()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClientThatStays();
        using var user = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        // The script of the frame says with a header that nobody is shown the answer: there is
        // no page to lead back to, and the theme is saved all the same.
        using var ofUser = await SendAsync(user, Browser.AntiforgeryTokenIn(await user.PageAsync(OfAccount)), "dark", OfAccount, asPart: true);

        Assert.Equal(HttpStatusCode.NoContent, ofUser.StatusCode);
        Assert.Null(ofUser.Headers.Location);
        Assert.Equal("Dark", ThemeOf(application, Ada));

        using var ofVisitor = await SendAsync(visitor, Browser.AntiforgeryTokenIn(await visitor.PageAsync(OfDevice)), "dark", OfDevice, asPart: true);

        Assert.Equal(HttpStatusCode.NoContent, ofVisitor.StatusCode);
        Assert.StartsWith($"{Cookie}=dark; ", Assert.Single(Browser.CookiesSetBy(ofVisitor)));

        // Without the token of a page it is refused, as the form is.
        using var forged = await SendAsync(user, "not-the-token", "light", OfAccount, asPart: true);

        Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        Assert.Equal("Dark", ThemeOf(application, Ada));
    }

    /// <summary>
    /// Presses the button of a theme on a page, as a browser without the script does: sends the
    /// form of the page to the address of the theme, and follows where the answer leads.
    /// </summary>
    /// <returns>The path the browser ends up at, and the page there.</returns>
    private static async Task<(string Path, string Page)> ChooseAsync(HttpClient client, string page, string theme)
    {
        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(await client.PageAsync(page)), theme, page);

        // A browser that does not follow by itself is led by hand.
        if (answer.StatusCode == HttpStatusCode.Redirect)
        {
            var (address, led) = await client.OpenAsync(answer.Headers.Location!.OriginalString);

            return (new Uri(client.BaseAddress!, address).AbsolutePath, led);
        }

        return (answer.RequestMessage!.RequestUri!.AbsolutePath, await answer.Content.ReadAsStringAsync(Cancellation));
    }

    /// <summary>Sends the form of a theme, and returns the answer itself.</summary>
    /// <param name="client">The browser.</param>
    /// <param name="token">The token against request forgery of the page that the form is on.</param>
    /// <param name="theme">The theme that the button names, or null for a form that names none.</param>
    /// <param name="back">The page that the form says to lead back to, or null for a form that says none.</param>
    /// <param name="asPart">Whether the script of the frame sends it, which is shown no page.</param>
    private static async Task<HttpResponseMessage> SendAsync(HttpClient client, string token, string? theme, string? back, bool asPart = false)
    {
        var fields = new List<KeyValuePair<string, string>> { new("__RequestVerificationToken", token) };

        if (theme is not null)
        {
            fields.Add(new(Field, theme));
        }

        if (back is not null)
        {
            fields.Add(new(Back, back));
        }

        using var request = new HttpRequestMessage(HttpMethod.Post, Saves) { Content = new FormUrlEncodedContent(fields) };

        if (asPart)
        {
            request.Headers.TryAddWithoutValidation("X-Ecnanib-Part", "frame");
        }

        return await client.SendAsync(request, Cancellation);
    }

    /// <summary>The theme that the row of an account says.</summary>
    private static string ThemeOf(AccountsApplication application, string email) =>
        application.Database.Scalar<string>($"SELECT theme FROM users WHERE email = '{email}'");

    /// <summary>The first element of a page, which says its theme.</summary>
    private static string RootOf(string page) => Root().Match(page).Value;

    /// <summary>Which of light and dark a page tells the browser that it may be.</summary>
    private static string ColorSchemeOf(string page) => Assert.Single(ColorScheme().Matches(page)).Groups[1].Value;

    /// <summary>The themes that a page offers, in its order, each with what its button says.</summary>
    private static (string Word, string Name)[] NamedChoicesOn(string page) =>
        [.. Choice().Matches(page).Select(choice => (choice.Groups[1].Value, choice.Groups[3].Value))];

    /// <summary>The theme whose button is the pressed one on a page.</summary>
    private static string ChosenOn(string page) =>
        Assert.Single(Choice().Matches(page), choice => choice.Groups[2].Value == "true").Groups[1].Value;

    /// <summary>What a page says under the choice: the one sentence of its cases that is not hidden.</summary>
    private static string SaidOn(string page) =>
        Assert.Single(Case().Matches(Says().Match(page).Value), sentence => !sentence.Groups[1].Success).Groups[2].Value;

    [GeneratedRegex("<html[^>]*>")]
    private static partial Regex Root();

    [GeneratedRegex("<meta name=\"color-scheme\" content=\"([^\"]*)\"")]
    private static partial Regex ColorScheme();

    // A button of the choice. The button of the bar names a theme too, and is no such button: it says no name.
    [GeneratedRegex("<button type=\"submit\" name=\"Theme\" value=\"([a-z]+)\" aria-pressed=\"(true|false)\">([^<]+)</button>")]
    private static partial Regex Choice();

    // The button of the bar, with the theme that it names: the one after the theme of the page.
    [GeneratedRegex("<button [^>]*id=\"theme-btn\"[^>]* name=\"Theme\" value=\"([a-z]+)\"")]
    private static partial Regex BarButton();

    [GeneratedRegex("<p class=\"fine\" data-says=\"theme\">.*?</p>", RegexOptions.Singleline)]
    private static partial Regex Says();

    [GeneratedRegex("<span data-case=\"[a-z-]+\"( hidden)?>([^<]*)</span>")]
    private static partial Regex Case();
}
