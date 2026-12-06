using System.Net;
using System.Text.Json;
using System.Text.RegularExpressions;
using Ecnanib.Accounts;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Persistence;
using Ecnanib.WebUi;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Migrations;

namespace Ecnanib.Tests.Animation;

/// <summary>
/// The user can reduce animation in settings (FR-ANI-4): the pages of a user move as their
/// device asks, which is what a new user and a visitor have, reduced, or in full, whatever the
/// device asks. The choice is saved to the account, as the theme is, and the server writes it
/// into every page that it answers with, beside the theme and ahead of the stylesheets. See
/// docs/motion.md.
/// </summary>
/// <remarks>
/// None of these tests drives a browser. What is held here is what a browser is sent: the first element of
/// a page, and the row of an account. That a page which says "reduce" is given nothing that
/// moves, that one which says "full" moves on every device, and that one which says nothing
/// follows the device, is the stylesheet's: see
/// <see cref="MotionStyleTests"/>.
/// </remarks>
public partial class MotionPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string OfAccount = WebUiModule.AppearancePath;
    private const string Form = "motion";
    private const string Field = "Motion";

    private const string Moving = "<html lang=\"en\">";
    private const string Reduced = "<html lang=\"en\" data-motion=\"reduce\">";
    private const string InFull = "<html lang=\"en\" data-motion=\"full\">";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public void The_choices_are_system_reduced_and_full_and_are_stored_by_these_names()
    {
        // A member is stored by its name, so a member that is renamed needs a migration.
        Assert.Equal(["System", "Reduced", "Full"], Enum.GetNames<Motion>());

        // The one of a new user, and of a visitor, is the one that nothing needs to say.
        Assert.Equal(Motion.System, default(Motion));
    }

    [Fact]
    public async Task The_pages_of_a_visitor_move_as_their_device_asks_and_nothing_is_stored_for_one()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();

        using var answer = await client.GetAsync("/", Cancellation);
        var page = await answer.Content.ReadAsStringAsync(Cancellation);

        // The page says nothing of it: the stylesheet follows the device.
        Assert.Equal(Moving, RootOf(page));

        // Nothing is saved on the device for it, and the page of the appearance of a visitor
        // offers the theme alone.
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.Contains("motion", StringComparison.OrdinalIgnoreCase));
        Assert.Empty(ChoicesOn(await client.PageAsync(WebUiModule.DeviceAppearancePath)));
    }

    [Fact]
    public async Task The_pages_of_a_new_user_move_as_their_device_asks()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        Assert.Equal("System", MotionOf(application, Ada));

        var page = await client.PageAsync(OfAccount);

        Assert.Equal(Moving, RootOf(page));
        Assert.Equal("system", ChosenOn(page));
    }

    [Fact]
    public async Task The_pages_of_an_account_from_before_the_setting_move_as_its_device_asks()
    {
        // A database of the version before, in which an account says nothing of it.
        var database = PostgresServer.CreateDatabase();
        using (var before = database.Context())
        {
            before.GetService<IMigrator>().Migrate("20261124151658_AddTheme");
        }

        database.Execute(
            $"""
            INSERT INTO users (id, email, password_hash, registered_at, email_verification_sets_password, two_factor_failed_codes, theme)
            VALUES ('{Guid.CreateVersion7()}', '{Ada}', 'not-a-hash', now(), FALSE, 0, 'Dark')
            """);

        // Starting this version migrates the database.
        using var application = new AccountsApplication(database: database);
        _ = application.Registration;

        Assert.Equal("System", MotionOf(application, Ada));
    }

    [Fact]
    public async Task A_user_reduces_what_moves_and_every_page_says_so()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The appearance offers the three under the theme, each a button with its name, and
        // says under them what the one that is chosen means.
        var before = await client.PageAsync(OfAccount);
        Assert.Contains("<h2>Motion</h2>", before);
        Assert.Equal([("system", "System"), ("reduced", "Reduced"), ("full", "Full")], NamedChoicesOn(before));
        Assert.Equal("system", ChosenOn(before));
        Assert.Equal("System follows your device.", SaidOn(before));
        Assert.True(before.IndexOf("<h2>Theme</h2>", StringComparison.Ordinal) < before.IndexOf("<h2>Motion</h2>", StringComparison.Ordinal));

        // What the device asks is the device's to say: the page holds the sentence of either,
        // and shows neither until the script of the frame has asked the device.
        Assert.Contains("<span data-case=\"system-reduce\" hidden>System follows your device, which asks for reduced motion.</span>", before);
        Assert.Contains("<span data-case=\"system-full\" hidden>System follows your device, which allows motion.</span>", before);

        var (path, after) = await client.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        // The page that comes back is the page of the appearance, and says "reduce", as the
        // stylesheet names it.
        Assert.Equal(OfAccount, path);
        Assert.Equal(Reduced, RootOf(after));
        Assert.Equal("reduced", ChosenOn(after));
        Assert.Equal("Non-essential animation is replaced by instant changes.", SaidOn(after));

        // It is saved to the account, by the name of the choice.
        Assert.Equal("Reduced", MotionOf(application, Ada));

        // Every page says it from then on: a page of the user, the start page, a legal
        // document, and the page of an address that has none.
        foreach (var address in new[] { "/", WebUiModule.DashboardPath, "/account", "/legal/terms" })
        {
            Assert.Equal(Reduced, RootOf(await client.PageAsync(address)));
        }

        var (_, missing) = await client.OpenAsync("/no-such-page");
        Assert.Contains("Page not found", missing);
        Assert.Equal(Reduced, RootOf(missing));

        // Also a page that asks for itself again without leaving the page that it is: the
        // browser then takes the mark from the answer.
        Assert.Equal(Reduced, RootOf(await client.AskAgainAsync(WebUiModule.DashboardPath)));

        // And back to what the device asks.
        (_, after) = await client.SubmitAsync(OfAccount, Form, (Field, "system"));
        Assert.Equal(Moving, RootOf(after));
        Assert.Equal("system", ChosenOn(after));
        Assert.Equal("System", MotionOf(application, Ada));
    }

    [Fact]
    public async Task What_a_page_says_of_it_is_ahead_of_its_stylesheets_and_no_script_puts_it_there()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        var page = await client.PageAsync(WebUiModule.DashboardPath);

        // The first element says it before the first stylesheet is named, so nothing of the
        // page moves while a stylesheet or a script is on its way.
        var root = Root().Match(page);
        var stylesheet = page.IndexOf("<link rel=\"stylesheet\"", StringComparison.Ordinal);

        Assert.True(root.Success && stylesheet > 0 && root.Index < stylesheet);
        Assert.Contains("data-motion=\"reduce\"", root.Value);
        Assert.DoesNotContain("<script", page[..stylesheet]);

        // It is said once, and nowhere else in the page.
        Assert.Equal(1, Regex.Count(page, "data-motion="));
    }

    [Fact]
    public async Task The_choice_holds_on_every_device_that_its_user_signs_in_on_and_on_none_once_they_sign_out()
    {
        using var application = new AccountsApplication();
        using var desk = application.CreateClient();
        using var phone = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);

        await desk.SignInAsync(Ada);
        await desk.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        // The first page that another browser is shown after signing in says it.
        var (path, start) = await phone.SignInAsync(Ada);

        Assert.Equal("/", path);
        Assert.Equal(Reduced, RootOf(start));

        // A change on one device is on the other with its next page.
        await phone.SubmitAsync(OfAccount, Form, (Field, "system"));

        Assert.Equal(Moving, RootOf(await desk.PageAsync(WebUiModule.DashboardPath)));

        // Signed out, the device is one of a visitor again: its pages move as it asks, and
        // the account keeps what it says.
        await phone.SubmitAsync(OfAccount, Form, (Field, "reduced"));
        var (_, signedOut) = await desk.SignOutAsync();

        Assert.Equal(Moving, RootOf(signedOut));
        Assert.Equal("Reduced", MotionOf(application, Ada));
    }

    [Fact]
    public async Task The_choice_of_a_user_is_saved_to_the_account_and_is_in_their_download()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClientThatStays();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        using var answer = await client.SendFormAsync(
            OfAccount, Form, Browser.AntiforgeryTokenIn(await client.PageAsync(OfAccount)), (Field, "reduced"));

        // The answer leads back to the page, by a request that changes nothing, and saves
        // nothing on the device.
        Assert.Equal(HttpStatusCode.Redirect, answer.StatusCode);
        Assert.Equal(OfAccount, new Uri(client.BaseAddress!, answer.Headers.Location!).AbsolutePath);
        Assert.DoesNotContain(Browser.CookiesSetBy(answer), cookie => cookie.Contains("motion", StringComparison.OrdinalIgnoreCase));

        Assert.Equal("Reduced", MotionOf(application, Ada));

        // The profile says what is stored, under the theme.
        var account = await client.PageAsync("/account");
        Assert.Contains("Motion: Reduced. Your choice is stored with your account, and is in a download.", account);

        // And it is in the download of what is stored about the user.
        var export = JsonDocument.Parse(await client.PageAsync(WebUiModule.ExportPath)).RootElement;
        Assert.Equal("Reduced", export.GetProperty("account").GetProperty("motion").GetString());
    }

    [Fact]
    public async Task The_theme_and_what_moves_are_chosen_each_by_itself()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        await ChooseThemeAsync(client, "dark");
        var (_, both) = await client.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        // The page says both, the theme first.
        Assert.Equal("<html lang=\"en\" data-theme=\"dark\" data-motion=\"reduce\">", RootOf(both));

        // A form saves its own choice, and leaves the other as it is.
        var light = await ChooseThemeAsync(client, "light");
        Assert.Equal("<html lang=\"en\" data-theme=\"light\" data-motion=\"reduce\">", RootOf(light));

        var (_, moving) = await client.SubmitAsync(OfAccount, Form, (Field, "system"));
        Assert.Equal("<html lang=\"en\" data-theme=\"light\">", RootOf(moving));

        Assert.Equal("Light", application.Database.Scalar<string>($"SELECT theme FROM users WHERE email = '{Ada}'"));
        Assert.Equal("System", MotionOf(application, Ada));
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
        await ada.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        Assert.Equal("Reduced", MotionOf(application, Ada));
        Assert.Equal("System", MotionOf(application, Grace));
        Assert.Equal(Moving, RootOf(await grace.PageAsync(OfAccount)));
    }

    [Fact]
    public async Task A_form_that_names_no_choice_saves_nothing()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.SubmitAsync(OfAccount, Form, (Field, "reduced"));

        foreach (var fields in new (string, string)[][] { [(Field, "fast")], [(Field, "reduce")], [(Field, "Reduced")], [(Field, "1")], [("Theme", "dark")], [] })
        {
            // The page comes back as it was, and says what it takes.
            var (path, page) = await client.SubmitAsync(OfAccount, Form, fields);

            Assert.Equal(OfAccount, path);
            Assert.Contains("<p class=\"form-error\" role=\"alert\">Choose System, Reduced, or Full.</p>", page);
            Assert.Equal("reduced", ChosenOn(page));
            Assert.Equal(Reduced, RootOf(page));
            Assert.Equal("Reduced", MotionOf(application, Ada));
        }

        // The field of the other form is not read for this one, so nothing of the theme changed.
        Assert.Equal("System", application.Database.Scalar<string>($"SELECT theme FROM users WHERE email = '{Ada}'"));
    }

    [Fact]
    public async Task A_user_has_the_pages_move_in_full_whatever_their_device_asks()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        using var phone = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var (path, after) = await client.SubmitAsync(OfAccount, Form, (Field, "full"));

        // The page that comes back says "full", which the stylesheet gives everything that
        // moves, also on a device that asks for reduced motion.
        Assert.Equal(OfAccount, path);
        Assert.Equal(InFull, RootOf(after));
        Assert.Equal("full", ChosenOn(after));
        Assert.Equal("Animation plays in full, even if the device asks for less.", SaidOn(after));

        // It is saved to the account, by the name of the choice, and is in the download.
        Assert.Equal("Full", MotionOf(application, Ada));
        Assert.Contains("Motion: Full. Your choice is stored with your account, and is in a download.", await client.PageAsync("/account"));

        var export = JsonDocument.Parse(await client.PageAsync(WebUiModule.ExportPath)).RootElement;
        Assert.Equal("Full", export.GetProperty("account").GetProperty("motion").GetString());

        // Every page says it from then on, on every device that the user signs in on.
        foreach (var address in new[] { "/", WebUiModule.DashboardPath, "/legal/terms" })
        {
            Assert.Equal(InFull, RootOf(await client.PageAsync(address)));
        }

        var (_, start) = await phone.SignInAsync(Ada);
        Assert.Equal(InFull, RootOf(start));

        // And from there to reduced, and back to what the device asks.
        (_, after) = await client.SubmitAsync(OfAccount, Form, (Field, "reduced"));
        Assert.Equal(Reduced, RootOf(after));
        Assert.Equal("Reduced", MotionOf(application, Ada));

        (_, after) = await client.SubmitAsync(OfAccount, Form, (Field, "system"));
        Assert.Equal(Moving, RootOf(after));
        Assert.Equal("System", MotionOf(application, Ada));
    }

    [Fact]
    public async Task The_page_shows_what_the_choice_does_with_an_example_ticket_that_a_button_stamps()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var page = await client.PageAsync(OfAccount);

        // A ticket that says that it is an example, with example figures.
        var ticket = Regex.Match(page, "<div class=\"ticket\" id=\"p-tk\">.*?</div>\\s*</div>\\s*</div>", RegexOptions.Singleline).Value;

        Assert.Contains("<b>OPEN LONG</b>", ticket);
        Assert.Contains("<span>Sample ticket</span>", ticket);
        Assert.Equal(
            ["ENT 64,210.5", "SL 63,880.0", "TP 64,870.0", "RISK 2.0%"],
            Regex.Matches(ticket, "<span>([A-Z]+)</span>\\s*<b>([^<]+)</b>").Select(figure => $"{figure.Groups[1].Value} {figure.Groups[2].Value}"));

        // The button sends nothing: it names the ticket, and holds the stamps that the script
        // of the preferences sets on it, in their order, each as the stylesheet draws it.
        var button = Regex.Match(page, "<button class=\"btn\" type=\"button\" data-stamps=\"p-tk\">.*?</button>", RegexOptions.Singleline).Value;

        Assert.Contains("Stamp it", button);
        Assert.Equal(
            ["stamp hit:Approved", "stamp hit:Reduced", "stamp hit bad:Vetoed", "stamp hit good:Filled"],
            Regex.Matches(button, "<span class=\"([a-z ]+)\">([^<]+)</span>").Select(stamp => $"{stamp.Groups[1].Value}:{stamp.Groups[2].Value}"));
        Assert.Contains("<template>", button);

        // No stamp is on the ticket as the page is written: a press sets the first.
        Assert.DoesNotContain("stamp", ticket);

        // The script is a file of this site, beside the others of the application.
        Assert.Matches("<script type=\"module\" src=\"prefs(\\.[a-z0-9]+)?\\.js\"></script>", page);
    }

    [Fact]
    public async Task A_form_without_the_token_of_its_page_is_refused()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // A form that another site posts for a user has no token of a page of this browser.
        using var answer = await client.SendFormAsync(OfAccount, Form, "not-the-token", (Field, "reduced"));

        Assert.Equal(HttpStatusCode.BadRequest, answer.StatusCode);
        Assert.Equal("System", MotionOf(application, Ada));
    }

    /// <summary>What the row of an account says of how much moves.</summary>
    private static string MotionOf(AccountsApplication application, string email) =>
        application.Database.Scalar<string>($"SELECT motion FROM users WHERE email = '{email}'");

    /// <summary>The first element of a page, which says its theme and how much of it moves.</summary>
    private static string RootOf(string page) => Root().Match(page).Value;

    /// <summary>The choices that a page offers, in its order.</summary>
    private static string[] ChoicesOn(string page) => [.. Choice().Matches(page).Select(choice => choice.Groups[1].Value)];

    /// <summary>The choices that a page offers, in its order, each with what its button says.</summary>
    private static (string Word, string Name)[] NamedChoicesOn(string page) =>
        [.. Choice().Matches(page).Select(choice => (choice.Groups[1].Value, choice.Groups[3].Value))];

    /// <summary>The choice whose button is the pressed one on a page.</summary>
    private static string ChosenOn(string page) =>
        Assert.Single(Choice().Matches(page), choice => choice.Groups[2].Value == "true").Groups[1].Value;

    /// <summary>What a page says under the choice: the one sentence of its cases that is not hidden.</summary>
    private static string SaidOn(string page) =>
        Assert.Single(Case().Matches(Says().Match(page).Value), sentence => !sentence.Groups[1].Success).Groups[2].Value;

    /// <summary>
    /// Presses the button of a theme on the page of the appearance, which is sent to the address
    /// of the theme, and follows where the answer leads.
    /// </summary>
    /// <returns>The page that the browser ends up at.</returns>
    private static async Task<string> ChooseThemeAsync(HttpClient client, string theme)
    {
        using var content = new FormUrlEncodedContent(
        [
            new("__RequestVerificationToken", Browser.AntiforgeryTokenIn(await client.PageAsync(OfAccount))),
            new("Theme", theme),
            new(WebUiModule.ReturnField, OfAccount),
        ]);

        using var answer = await client.PostAsync(WebUiModule.ThemePath, content, Cancellation);

        Assert.Equal(OfAccount, answer.RequestMessage!.RequestUri!.AbsolutePath);

        return await answer.Content.ReadAsStringAsync(Cancellation);
    }

    [GeneratedRegex("<html[^>]*>")]
    private static partial Regex Root();

    [GeneratedRegex("<button type=\"submit\" name=\"Motion\" value=\"([a-z]+)\" aria-pressed=\"(true|false)\">([^<]+)</button>")]
    private static partial Regex Choice();

    [GeneratedRegex("<p class=\"fine\" data-says=\"motion\">.*?</p>", RegexOptions.Singleline)]
    private static partial Regex Says();

    [GeneratedRegex("<span data-case=\"[a-z-]+\"( hidden)?>([^<]*)</span>")]
    private static partial Regex Case();
}
