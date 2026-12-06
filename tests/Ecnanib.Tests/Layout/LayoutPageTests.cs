using System.Net;
using System.Reflection;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Layout;
using Ecnanib.WebUi.Live;
using Microsoft.AspNetCore.Components;

namespace Ecnanib.Tests.Layout;

/// <summary>
/// The UI is a responsive web application, usable at desktop and mobile widths (FR-UI-1), with
/// navigation to every screen (FR-UI-2). These tests hold the frame that every page is written
/// in: the link past the bar, the bar, the strip under it, the content, and the foot; the mark
/// of the screen that is open; what the bar holds for a user and for a visitor; the sections
/// of the preferences; and the navigation at the foot of a narrow screen, which needs no
/// script. What each screen is and what leads to it is in <see cref="ScreenRuleTests"/>. See
/// docs/layout.md.
/// </summary>
/// <remarks>
/// None of these tests drives a browser: what a page looks like at a width is seen by hand, as
/// docs/layout.md says. What is held here is what the look rests on: the elements of the frame,
/// and the rules of the stylesheet that make one frame of them at both widths. What the button
/// of the theme and the button of the strip do is held by <c>ThemeButtonTests</c> and
/// <see cref="PauseButtonTests"/>.
/// </remarks>
public partial class LayoutPageTests
{
    private const string Ada = "ada@example.com";
    private const string Olive = "olive@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    private static readonly string[] LegalPaths = ["/legal/terms", "/legal/privacy", "/legal/risk-disclosure"];

    // What the foot of every page says of whose service this is, word for word (NFR-LEG-4). A
    // word of it that changes is a change of what the service says of itself and of others:
    // see "Names and logos" in docs/legal.md.
    private const string Independence =
        "Ecnanib is an independent service. It is not affiliated with, endorsed by, or sponsored by Binance " +
        "or by the providers of Claude, Gemini, GPT, and Grok. Those names say which services it works with, " +
        "and are trademarks of their owners.";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task Every_page_has_the_link_past_the_bar_the_bar_the_strip_the_content_and_the_foot()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        // Every page there is, so that a page which is added later is looked at too. A page that
        // is not for whoever asks answers with another page, which has the frame as well.
        var paths = Pages().ToList();
        Assert.Contains(WebUiModule.HomePath, paths);
        Assert.Contains(WebUiModule.DashboardPath, paths);
        Assert.Contains(WebUiModule.MarketsPath, paths);
        Assert.Contains(WebUiModule.OperatorStatusPath, paths);

        foreach (var path in paths)
        {
            foreach (var client in new[] { visitor, user })
            {
                using var answer = await client.GetAsync(path, Cancellation);

                AssertHasTheFrame(path, await answer.Content.ReadAsStringAsync(Cancellation));
            }
        }
    }

    [Fact]
    public async Task The_link_past_the_bar_leads_to_the_content_of_the_page_that_it_is_on()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The pages share one base address, so the link names its page, with what follows the
        // question mark of its address. The browser follows it by itself.
        foreach (var address in new[] { "/", "/account", "/usage?period=30" })
        {
            var page = Read(await client.PageAsync(address));
            var link = Assert.Single(page.QuerySelectorAll("a.skip-link"));

            Assert.Equal($"{address}#{Screens.ContentId}", link.GetAttribute("href"));
            Assert.Equal("false", link.GetAttribute("data-enhance-nav"));
            Assert.Equal("Skip to the content", Said(link));

            // What it leads to is the content, which takes the focus then and is no stop of the keyboard otherwise.
            var content = Assert.Single(page.QuerySelectorAll($"#{Screens.ContentId}"));

            Assert.Equal("main", content.LocalName);
            Assert.Equal("-1", content.GetAttribute("tabindex"));
        }

        Assert.Equal("view", Screens.ContentId);
    }

    [Fact]
    public async Task The_bar_of_a_user_holds_the_navigation_the_theme_the_notifications_and_the_account()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var page = Read(await client.PageAsync(WebUiModule.DashboardPath));
        var bar = BarOf(page);

        // The name of the service, which leads to the start page and says so to a screen reader,
        // beginning with the name as it is written.
        var brand = Assert.Single(bar.QuerySelectorAll("a.brand"));

        Assert.Equal(WebUiModule.HomePath, brand.GetAttribute("href"));
        Assert.Equal("Ecnanib", Said(brand));
        Assert.Equal("Ecnanib, welcome page", brand.GetAttribute("aria-label"));

        // The navigation, in its order, with how many agents the user has beside their link.
        var navigation = Assert.Single(bar.QuerySelectorAll("nav"));

        Assert.Equal("Main", navigation.GetAttribute("aria-label"));
        Assert.Equal(
            [
                ("Dashboard", "/dashboard"),
                ("Markets", "/markets"),
                ("Agents", "/agents"),
                ("Experience", "/experience"),
                ("Model catalog", "/catalog"),
                ("Preferences", "/account/appearance"),
            ],
            LinksOf(navigation));
        Assert.Equal("0", Said(Assert.Single(navigation.QuerySelectorAll("a[href='/agents'] .cnt"))));

        // The button of the theme, which is a form of its own, so it works without a script.
        var theme = Assert.Single(bar.QuerySelectorAll($"form[action='{WebUiModule.ThemePath}'] button[type='submit']"));

        Assert.Equal("Theme: system. Change theme", theme.GetAttribute("aria-label"));

        // The notifications: a button that says how many are not read, and what it opens,
        // which is the browser's own to open and to put away.
        var bell = Assert.Single(bar.QuerySelectorAll($"button#{LiveBell.BellId}"));

        Assert.Equal("Notifications", bell.GetAttribute("aria-label"));
        Assert.Equal(LiveBell.PopId, bell.GetAttribute("popovertarget"));

        var told = Assert.Single(page.QuerySelectorAll($"#{LiveBell.PopId}[popover]"));

        Assert.Equal("dialog", told.GetAttribute("role"));
        Assert.Equal("Notifications", told.GetAttribute("aria-label"));
        Assert.Equal("Nothing yet. Trades, halts, and catalog changes appear here.", Said(Assert.Single(told.QuerySelectorAll(".empty"))));
        Assert.Contains(("All your notifications", "/notifications"), LinksOf(told));
        Assert.Equal("Close", Said(Assert.Single(told.QuerySelectorAll($"button[popovertarget='{LiveBell.PopId}'][popovertargetaction='hide']"))));

        // The account: a button with a name, and behind it who is signed in, where the account
        // leads, and the button that signs out, which is a form of its own.
        var account = Assert.Single(bar.QuerySelectorAll($"button#{MainLayout.AccountButtonId}"));

        Assert.Equal("Your account", account.GetAttribute("aria-label"));
        Assert.Equal(MainLayout.AccountPopId, account.GetAttribute("popovertarget"));

        var behind = Assert.Single(page.QuerySelectorAll($"#{MainLayout.AccountPopId}[popover]"));

        Assert.Equal("dialog", behind.GetAttribute("role"));
        Assert.Equal("Your account", behind.GetAttribute("aria-label"));
        Assert.Contains(Ada, Said(behind));
        Assert.Equal([("Profile", "/account"), ("AI usage", "/usage"), ("Notifications", "/notifications")], LinksOf(behind));

        var signOut = Assert.Single(behind.QuerySelectorAll($"form#{Screens.SignOutFormId}"));

        Assert.Equal(WebUiModule.SignOutPath, signOut.GetAttribute("action"));
        Assert.Equal("post", signOut.GetAttribute("method"));
        Assert.Equal("Sign out", Said(Assert.Single(signOut.QuerySelectorAll("button[type='submit']"))));

        // Under the bar, the strip: what pauses the pages, and the prices with where they are from.
        var strip = Assert.Single(page.QuerySelectorAll("body > div.strip"));
        var pauses = Assert.Single(strip.QuerySelectorAll($"[role='group'][aria-label='Live updates'] form[action='{WebUiModule.LivePath}'] button[type='submit']"));

        Assert.Equal("Pause live updates", pauses.GetAttribute("aria-label"));
        Assert.Equal("Reference prices from Binance", Assert.Single(strip.QuerySelectorAll($"#{StripPrices.TickerId}[role='group']")).GetAttribute("aria-label"));
        Assert.StartsWith("Prices are from Binance’s public market data", Said(Assert.Single(strip.QuerySelectorAll("p.simnote"))), StringComparison.Ordinal);

        // The forms of the frame are these four, and each carries the token of its page (NFR-SEC-5).
        var forms = page.QuerySelectorAll("form").Where(form => form.Closest("main") is null).ToList();

        Assert.Equal(
            [WebUiModule.ThemePath, WebUiModule.LivePath, WebUiModule.SignOutPath, WebUiModule.NotificationsSeenPath],
            forms.Select(form => form.GetAttribute("action")));
        Assert.All(forms, form => Assert.Single(form.QuerySelectorAll("input[type='hidden'][name='__RequestVerificationToken']")));
    }

    /// <summary>
    /// The mark on the button of the notifications is text that shows, so the name of the
    /// button holds it (NFR-USA-1; WCAG 2.1, 2.5.3): whoever speaks to the device says what they
    /// see. A mark of <c>9+</c> shows a nine, and a name that said 26 would not hold it.
    /// </summary>
    [Theory]
    [InlineData(1, "1", "Notifications, 1 new")]
    [InlineData(9, "9", "Notifications, 9 new")]
    [InlineData(10, "9+", "Notifications, more than 9 new")]
    [InlineData(26, "9+", "Notifications, more than 9 new")]
    public void The_name_of_the_button_of_the_notifications_says_the_number_that_its_mark_shows(int unread, string mark, string name)
    {
        Assert.Equal(mark, Screens.UnreadMark(unread));
        Assert.Equal(name, Screens.NotificationsButton(unread));

        // Word for word, as the rule of the pages reads it: a sign is no word.
        Assert.Contains(mark.TrimEnd('+'), name.Split(' ', ','));
    }

    [Fact]
    public async Task The_bar_marks_the_screen_that_is_open_and_no_other()
    {
        using var application = AgentsApplication.With(new StandInMarketData(), new TestClock(Morning));
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        // A page that stores a key opens for a user who has just proved who they are.
        await client.ConfirmIdentityAsync();

        // A link says "page" of the very page it leads to, and "true" of a page that is a part
        // of its screen. The preferences have the navigation of their sections, which says it
        // too. A page that the bar does not lead to marks nothing in it: the account of the bar
        // leads to the AI usage and to the notifications.
        (string Path, string[] Bar, string[] Sections)[] pages =
        [
            ("/", [], []),
            ("/dashboard", ["Dashboard=page"], []),
            ("/markets", ["Markets=page"], []),
            ("/agents", ["Agents=page"], []),
            ("/agents/new", ["Agents=true"], []),
            ($"/agents/{agent}", ["Agents=true"], []),
            ($"/agents/{agent}/state", ["Agents=true"], []),
            ("/experience", ["Experience=page"], []),
            ("/experience/lessons", ["Experience=true"], []),
            ("/usage", [], []),
            ("/catalog", ["Model catalog=page"], []),
            ("/notifications", [], []),
            ("/account/appearance", ["Preferences=page"], ["Appearance=page"]),
            ("/account/keys", ["Preferences=true"], ["API keys=page"]),

            // The page that takes a key is a dialog of its own, without the sections around it.
            ("/account/keys/ai/claude", ["Preferences=true"], []),
            ("/account/notifications", ["Preferences=true"], ["Notifications=page"]),
            ("/account", ["Preferences=true"], ["Profile=page"]),
            ("/account/two-factor", ["Preferences=true"], ["Security=page"]),
        ];

        foreach (var (path, bar, sections) in pages)
        {
            var page = Read(await client.PageAsync(path));

            Assert.Equal(bar, Marked(BarOf(page)));
            Assert.Equal(sections, Marked(SectionsOf(page)));

            // The navigation at the foot of a narrow screen marks what the bar marks, among the
            // screens that it has room for and among the further pages behind its button.
            var narrow = Marked(page.QuerySelector("nav.bnav")).Concat(Marked(page.QuerySelector($"#{MainLayout.MorePopId}"))).ToArray();

            Assert.Equal(path == "/" ? ["Welcome=page"] : bar, narrow);
        }
    }

    [Fact]
    public async Task A_visitor_is_shown_the_start_page_and_the_ways_in_and_nothing_of_a_user()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();

        var markup = await client.PageAsync("/");
        var page = Read(markup);
        var bar = BarOf(page);

        // The bar: the name of the service, which leads to the start page, the button of the
        // theme, and the two ways in.
        Assert.Equal(WebUiModule.HomePath, Assert.Single(bar.QuerySelectorAll("a.brand")).GetAttribute("href"));
        Assert.Equal([("Ecnanib", "/"), ("Sign in", "/sign-in"), ("Register", "/register")], LinksOf(bar));
        Assert.Empty(Marked(bar));

        // Nothing of it is for a user: no navigation, no notifications, no account, nothing at
        // the foot of a narrow screen, and nothing that pauses. Its one form is the button of
        // the theme, which a visitor has for their device (FR-THM-3).
        Assert.Empty(bar.QuerySelectorAll("nav"));
        Assert.Empty(page.QuerySelectorAll("[popover], [popovertarget], nav.bnav, nav.seg"));
        Assert.Equal(WebUiModule.ThemePath, Assert.Single(page.QuerySelectorAll("form")).GetAttribute("action"));
        Assert.DoesNotContain("Sign out", page.Body!.TextContent, StringComparison.Ordinal);

        // The strip has the prices as they were when the page was written, and makes no connection.
        var strip = Assert.Single(page.QuerySelectorAll("body > div.strip"));

        Assert.Single(strip.QuerySelectorAll($"[data-live='written'] #{StripPrices.TickerId}"));
        Assert.DoesNotContain("<!--Blazor:{\"type\":\"server\"", markup, StringComparison.Ordinal);

        // The foot leads to the legal documents, and says the risk in a sentence.
        var foot = Assert.Single(page.QuerySelectorAll("footer"));

        Assert.Equal(
            [("Terms of Service", "/legal/terms"), ("Privacy Policy", "/legal/privacy"), ("Risk disclosure", "/legal/risk-disclosure")],
            LinksOf(foot));
        Assert.Contains("Automated trading can lose all of the capital you allocate.", Said(foot), StringComparison.Ordinal);

        // The start page says what the service is, and leads on.
        var content = ContentOf(page);

        Assert.Equal("AI trading agents on Binance", page.Title);
        Assert.Equal("Four AI models. One trading desk.", Said(Assert.Single(content.QuerySelectorAll("h1"))));
        Assert.Contains(("Create an account", "/register"), LinksOf(content));
        Assert.Contains(("Sign in", "/sign-in"), LinksOf(content));
        Assert.Contains(("risk disclosure", "/legal/risk-disclosure"), LinksOf(content));
        Assert.DoesNotContain(LinksOf(content), link => link.Path == WebUiModule.DashboardPath);

        // On the page of a way in, the bar says that it is open.
        Assert.Equal(["Sign in=page"], Marked(BarOf(Read(await client.PageAsync("/sign-in")))));
        Assert.Equal(["Register=page"], Marked(BarOf(Read(await client.PageAsync("/register")))));

        // Signed in, the same page leads to what is the user's, and no longer in.
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        content = ContentOf(Read(await client.PageAsync("/")));

        Assert.Equal("Four AI models. One trading desk.", Said(Assert.Single(content.QuerySelectorAll("h1"))));
        Assert.Contains(("Open the dashboard", "/dashboard"), LinksOf(content));
        Assert.Contains(("Create an agent", "/agents/new"), LinksOf(content));
        Assert.DoesNotContain(LinksOf(content), link => link.Path is "/register" or "/sign-in");
    }

    [Fact]
    public async Task A_start_page_of_a_closed_registration_says_so_and_does_not_lead_to_it()
    {
        using var application = new AccountsApplication(registrationOpen: false);
        using var client = application.CreateClient();

        var page = Read(await client.PageAsync("/"));

        Assert.Contains("Registration is closed. No new accounts are being accepted at the moment.", Said(ContentOf(page)), StringComparison.Ordinal);
        Assert.Empty(page.QuerySelectorAll("a[href='/register']"));
        Assert.Equal([("Ecnanib", "/"), ("Sign in", "/sign-in")], LinksOf(BarOf(page)));
    }

    [Fact]
    public async Task The_preferences_have_a_navigation_of_their_sections_on_their_pages_and_on_no_other()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // How the pages look, the keys, and the notifications first, and then the account
        // itself: the settings of the specification, as the sections of the preferences.
        (string Text, string Path)[] sections =
        [
            ("Appearance", "/account/appearance"),
            ("API keys", "/account/keys"),
            ("Notifications", "/account/notifications"),
            ("Profile", "/account"),
            ("Security", "/account/two-factor"),
        ];

        foreach (var (_, path) in sections)
        {
            var page = Read(await client.PageAsync(path));
            var navigation = Assert.Single(page.QuerySelectorAll("nav.seg"));

            Assert.Equal("Preferences section", navigation.GetAttribute("aria-label"));
            Assert.Equal(sections, LinksOf(navigation));

            // It is in the content, under the heading of the preferences, which every section has.
            var heading = Assert.Single(page.QuerySelectorAll("h1"));

            Assert.Equal("Preferences", Said(heading));
            Assert.NotNull(navigation.Closest($"main#{Screens.ContentId}"));
            Assert.True(Follows(heading, navigation), $"The sections of the preferences do not stand under the heading of {path}.");
        }

        foreach (var path in new[] { "/", "/dashboard", "/agents", "/catalog", "/notifications", "/usage", "/legal/terms" })
        {
            Assert.Null(SectionsOf(Read(await client.PageAsync(path))));
        }

        // A page under the account that is for visitors has none: nobody is signed in on it.
        Assert.Null(SectionsOf(Read(await visitor.PageAsync(WebUiModule.AccountDeletedPath))));
    }

    [Fact]
    public async Task The_page_of_the_appearance_is_among_the_preferences_and_takes_the_choices_of_a_theme_of_what_moves_and_of_the_times()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var client = application.CreateClient();

        // A visitor is sent to sign in, as on every page of the preferences.
        Assert.Equal(
            SessionAuthentication.PageWith(SessionAuthentication.SignInPath, WebUiModule.AppearancePath),
            (await visitor.OpenAsync(WebUiModule.AppearancePath)).Address);

        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var page = Read(await client.PageAsync(WebUiModule.AppearancePath));
        var content = ContentOf(page);

        Assert.Equal("Preferences", Said(Assert.Single(content.QuerySelectorAll("h1"))));
        Assert.Equal(["Theme", "Motion", "Time zone"], content.QuerySelectorAll("h2").Select(Said));
        Assert.Contains("System follows your device and switches with it.", Said(content), StringComparison.Ordinal);
        Assert.DoesNotContain("is not built yet.", Said(content), StringComparison.Ordinal);

        // It has the navigation of the sections, as every page of the preferences has.
        Assert.Equal(["Appearance=page"], Marked(SectionsOf(page)));

        // Three forms: the choice of a theme, which is posted where the button of the bar is,
        // the choice of how much moves, and the choice of the time zone that the pages write a
        // time in. Each choice is a button of its form, which says whether it is the one that
        // holds, so a press saves it. Nothing is typed: the field of the last form that carries
        // the time zone of the device is hidden, and a script writes it. What the choices do is
        // held by ThemePageTests, MotionPageTests, and TimePageTests.
        var forms = content.QuerySelectorAll("form");

        Assert.Equal(3, forms.Length);
        Assert.Equal(WebUiModule.ThemePath, forms[0].GetAttribute("action"));
        Assert.Equal(
            [
                "Theme=system:true", "Theme=light:false", "Theme=dark:false",
                "Motion=system:true", "Motion=reduced:false", "Motion=full:false",
                "Times=device:true", "Times=utc:false",
            ],
            content.QuerySelectorAll("form [role='group'] button[type='submit']")
                .Select(choice => $"{choice.GetAttribute("name")}={choice.GetAttribute("value")}:{choice.GetAttribute("aria-pressed")}"));
        Assert.Equal(["Theme", "Motion", "Time zone"], content.QuerySelectorAll("form [role='group']").Select(group => group.GetAttribute("aria-label")));
        Assert.All(content.QuerySelectorAll("input"), input => Assert.Equal("hidden", input.GetAttribute("type")));
        Assert.Empty(content.QuerySelectorAll("select, textarea"));
    }

    [Fact]
    public async Task The_navigation_of_a_narrow_screen_is_at_its_foot_and_opens_its_further_pages_without_a_script()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var markup = await client.PageAsync("/");
        var page = Read(markup);

        // At the foot of a narrow screen: the first screens of the bar, each with its drawing,
        // which says nothing, and a button for the others.
        var navigation = Assert.Single(page.QuerySelectorAll("nav.bnav"));

        Assert.Equal("Main, at the foot of the screen", navigation.GetAttribute("aria-label"));
        Assert.Equal(
            [("Dashboard", "/dashboard"), ("Markets", "/markets"), ("Agents", "/agents"), ("Experience", "/experience")],
            LinksOf(navigation));
        Assert.All(navigation.QuerySelectorAll("a"), link => Assert.Equal("true", Assert.Single(link.QuerySelectorAll("svg")).GetAttribute("aria-hidden")));

        // What opens the others is a button that names a part which pops up: the browser itself
        // opens it and puts it away, also by keyboard and with Escape. Its name holds what it shows.
        var more = Assert.Single(navigation.QuerySelectorAll("button"));

        Assert.Equal("button", more.GetAttribute("type"));
        Assert.Equal("More", Said(more));
        Assert.Equal("More pages", more.GetAttribute("aria-label"));
        Assert.Equal(MainLayout.MorePopId, more.GetAttribute("popovertarget"));

        var further = Assert.Single(page.QuerySelectorAll($"#{MainLayout.MorePopId}"));

        Assert.True(further.HasAttribute("popover"), "What holds the further pages is no part that the browser opens by itself.");
        Assert.Equal("dialog", further.GetAttribute("role"));
        Assert.Equal("More pages", further.GetAttribute("aria-label"));
        Assert.Equal(
            [("Model catalog", "/catalog"), ("Preferences", "/account/appearance"), ("Welcome", "/")],
            LinksOf(Assert.Single(further.QuerySelectorAll("nav"))));

        // Together they lead where the bar leads, and to the start page.
        Assert.Equal(
            LinksOf(Assert.Single(BarOf(page).QuerySelectorAll("nav"))).Append(("Welcome", "/")),
            LinksOf(navigation).Concat(LinksOf(further)));

        // The page takes nothing for it: no field to tick opens anything, and every button
        // that opens a part names one that the page has, which the browser opens.
        Assert.Empty(page.QuerySelectorAll("input[type='checkbox'], input[type='radio'], details"));
        Assert.All(
            page.QuerySelectorAll("[popovertarget]"),
            opener => Assert.True(
                page.GetElementById(opener.GetAttribute("popovertarget")!)?.HasAttribute("popover") == true,
                $"A button opens \"{opener.GetAttribute("popovertarget")}\", which is no part that the browser opens by itself."));

        // The stylesheet that every page links makes one frame of this at both widths. The
        // navigation at the foot is not shown, and below one width it is, and the navigation of
        // the bar is not. And the page says that it is as wide as the device, and is light or
        // dark as the device is set.
        var styles = await client.GetStringAsync(Stylesheet().Match(markup).Groups[1].Value, Cancellation);

        Assert.Contains(".bnav{display:none}", styles, StringComparison.Ordinal);
        Assert.Matches(NarrowScreen(), styles);
        Assert.StartsWith(
            "width=device-width, initial-scale=1",
            page.QuerySelector("head > meta[name='viewport']")?.GetAttribute("content") ?? string.Empty,
            StringComparison.Ordinal);
        Assert.Equal("light dark", page.QuerySelector("head > meta[name='color-scheme']")?.GetAttribute("content"));
    }

    [Fact]
    public async Task The_bar_leads_an_operator_to_the_operator_status_screen_and_nobody_else()
    {
        using var application = new AccountsApplication(
            settings: file => file.WithJson("Application:Operators", $"[ \"{Olive}\" ]"));
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        using var anOperator = application.CreateClient();

        await application.RegisterVerifiedAsync(Ada);
        await application.RegisterVerifiedAsync(Olive);
        await user.SignInAsync(Ada);
        await anOperator.SignInAsync(Olive);

        // The link is shown to whom the screen opens for: last in the bar, and among the
        // further pages of a narrow screen.
        static IEnumerable<IElement> Leading(IHtmlDocument page) => page.QuerySelectorAll($"a[href='{WebUiModule.OperatorStatusPath}']");

        Assert.Empty(Leading(Read(await visitor.PageAsync("/"))));
        Assert.Empty(Leading(Read(await user.PageAsync("/"))));

        foreach (var path in new[] { "/", "/account" })
        {
            var hers = Read(await anOperator.PageAsync(path));

            Assert.Equal(("Operator", "/operator"), LinksOf(Assert.Single(BarOf(hers).QuerySelectorAll("nav"))).Last());
            Assert.Contains(("Operator", "/operator"), LinksOf(Assert.Single(hers.QuerySelectorAll($"#{MainLayout.MorePopId}"))));
            Assert.Equal(2, Leading(hers).Count());
        }

        // An operator opens the screen, which shows how the service stands, and that it is open.
        var page = Read(await anOperator.PageAsync(WebUiModule.OperatorStatusPath));

        Assert.Equal("Operator", Said(Assert.Single(page.QuerySelectorAll("h1"))));
        Assert.Contains("This is how the service stood on ", Said(ContentOf(page)), StringComparison.Ordinal);
        Assert.Equal(["Operator=page"], Marked(BarOf(page)));

        // The screen leads to the page of the global halt, which is a part of it: with a switch
        // that opens that page, and with a link where no script runs. The bar marks the screen
        // there, and the page leads back (FR-OPS-3).
        Assert.Equal(WebUiModule.GlobalHaltPath, Assert.Single(ContentOf(page).QuerySelectorAll("input[type='checkbox'][data-modal]")).GetAttribute("data-modal"));
        Assert.Contains($"<a href=\"{WebUiModule.GlobalHaltPath}\" class=\"btn btn-sm\">Change the global halt</a>", Assert.Single(ContentOf(page).QuerySelectorAll("noscript")).InnerHtml, StringComparison.Ordinal);

        var halt = Read(await anOperator.PageAsync(WebUiModule.GlobalHaltPath));

        Assert.Equal("Turn on the global halt?", Said(Assert.Single(halt.QuerySelectorAll("h1"))));
        Assert.Equal(["Operator=true"], Marked(BarOf(halt)));

        var back = Assert.Single(ContentOf(halt).QuerySelectorAll($"a[href='{WebUiModule.OperatorStatusPath}']"));

        Assert.Equal("Cancel", Said(back));
        Assert.True(back.HasAttribute("data-close"));

        // A user who is not an operator is refused, and is told no more than that there is no
        // page for them (NFR-SEC-3). They stay signed in.
        using (var refused = await user.GetAsync(WebUiModule.OperatorStatusPath, Cancellation))
        {
            var said = Read(await refused.Content.ReadAsStringAsync(Cancellation));

            Assert.Equal(HttpStatusCode.Forbidden, refused.StatusCode);
            Assert.Equal("Page not found", Said(Assert.Single(said.QuerySelectorAll("h1"))));
            Assert.Empty(Leading(said));
            Assert.DoesNotContain("Operator", Said(said.Body!), StringComparison.Ordinal);

            // The bar of a user is around what they are told, whole: with what it shows of the
            // notifications, and with the button that signs out.
            Assert.Single(said.QuerySelectorAll($"header.bar button#{LiveBell.BellId}"));
            Assert.Single(said.QuerySelectorAll($"form#{Screens.SignOutFormId}"));
            Assert.Empty(said.QuerySelectorAll("[role='alert']:not([hidden]):not(#blazor-error-ui)"));
        }

        // A visitor is sent to sign in, and from there back.
        Assert.Equal(
            SessionAuthentication.PageWith(SessionAuthentication.SignInPath, WebUiModule.OperatorStatusPath),
            (await visitor.OpenAsync(WebUiModule.OperatorStatusPath)).Address);
    }

    [Fact]
    public async Task Every_page_says_that_the_global_halt_is_on_and_leads_an_operator_to_where_it_is_switched()
    {
        using var application = new AccountsApplication(
            settings: file => file.WithJson("Application:Operators", $"[ \"{Olive}\" ]"));
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        using var anOperator = application.CreateClient();

        await application.RegisterVerifiedAsync(Ada);
        await application.RegisterVerifiedAsync(Olive);
        await user.SignInAsync(Ada);
        await anOperator.SignInAsync(Olive);

        // While the halt is off, no page says anything of it.
        Assert.Empty(Read(await user.PageAsync(WebUiModule.DashboardPath)).QuerySelectorAll("#halt-banner"));

        await anOperator.SubmitAsync(WebUiModule.GlobalHaltPath, "halt-on");

        // While it is on, every page says so above its content, to a screen reader as a status,
        // in words and with a drawing that says nothing (FR-OPS-3).
        foreach (var (client, path) in new[] { (visitor, "/"), (user, "/"), (user, WebUiModule.DashboardPath), (anOperator, WebUiModule.AccountPath) })
        {
            var page = Read(await client.PageAsync(path));
            var notice = Assert.Single(page.QuerySelectorAll("#halt-banner"));

            Assert.Equal("status", notice.GetAttribute("role"));
            Assert.StartsWith(
                "Global halt is on. No agent opens a new position. Open positions stay managed and protected.", Said(notice), StringComparison.Ordinal);
            Assert.Equal("true", Assert.Single(notice.QuerySelectorAll("svg")).GetAttribute("aria-hidden"));
            Assert.True(Follows(Assert.Single(page.QuerySelectorAll("body > div.strip")), notice) && Follows(notice, ContentOf(page)));

            // An operator is led to where the halt is switched, and nobody else is.
            (string Text, string Path)[] leads = client == anOperator ? [("Open Operator", WebUiModule.OperatorStatusPath)] : [];

            Assert.Equal(leads, LinksOf(notice));
        }
    }

    [Fact]
    public async Task An_address_that_has_no_page_says_so_with_the_bar_around_it()
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();

        using var answer = await client.GetAsync("/no-such-page", Cancellation);
        var markup = await answer.Content.ReadAsStringAsync(Cancellation);
        var page = Read(markup);

        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
        Assert.Equal("Page not found", page.Title);
        Assert.Equal("Page not found", Said(Assert.Single(page.QuerySelectorAll("h1"))));
        Assert.Contains("There is no page for you at this address.", Said(ContentOf(page)), StringComparison.Ordinal);
        Assert.Equal([("Back to the start page", "/")], LinksOf(ContentOf(page)));
        AssertHasTheFrame("/no-such-page", markup);

        // The address of the browser is the one that was asked for, and the link past the bar
        // names that one, so following it leaves the page where it is.
        using var asked = await client.GetAsync("/no-such/page?of=any", Cancellation);
        var link = Assert.Single(Read(await asked.Content.ReadAsStringAsync(Cancellation)).QuerySelectorAll("a.skip-link"));

        Assert.Equal($"/no-such/page?of=any#{Screens.ContentId}", link.GetAttribute("href"));
    }

    /// <summary>
    /// Holds a page to the frame: the viewport of the device, the link past the bar ahead of
    /// everything, one bar with the name of the service, one strip, one content, which that link
    /// leads to, and one foot with the legal documents and whose service this is.
    /// </summary>
    private static void AssertHasTheFrame(string path, string markup)
    {
        void Holds(bool held, string what) => Assert.True(held, $"The page at {path} {what}.");

        var page = Read(markup);

        Holds(
            page.QuerySelector("head > meta[name='viewport']")?.GetAttribute("content")?.StartsWith("width=device-width, initial-scale=1", StringComparison.Ordinal) == true,
            "does not say that it is as wide as the device");

        var skips = page.QuerySelectorAll("a.skip-link");
        var bars = page.QuerySelectorAll("header");
        var strips = page.QuerySelectorAll("body > div.strip");
        var contents = page.QuerySelectorAll("main");
        var feet = page.QuerySelectorAll("footer");

        Holds(skips.Length == 1 && page.Body?.FirstElementChild == skips[0], "does not start with the one link past the bar");
        Holds(bars.Length == 1 && bars[0].ParentElement == page.Body && bars[0].ClassList.Contains("bar"), "does not have the one bar");
        Holds(strips.Length == 1, "does not have the one strip under the bar");
        Holds(
            contents.Length == 1 && contents[0].Id == Screens.ContentId && contents[0].GetAttribute("tabindex") == "-1",
            "does not have the one content that the link past the bar leads to");
        Holds(feet.Length == 1, "does not have the one foot");

        Holds(
            skips[0].GetAttribute("href")?.EndsWith($"#{Screens.ContentId}", StringComparison.Ordinal) == true,
            "has a link past the bar that does not lead to its content");
        Holds(
            Follows(skips[0], bars[0]) && Follows(bars[0], strips[0]) && Follows(strips[0], contents[0]) && Follows(contents[0], feet[0]),
            "does not have the link past the bar, the bar, the strip, the content, and the foot in that order");
        Holds(page.QuerySelectorAll("h1").Length == 1 && contents[0].QuerySelector("h1") is not null, "does not have its one heading in its content");

        var brand = bars[0].QuerySelector("a.brand");

        Holds(
            brand?.GetAttribute("href") == WebUiModule.HomePath && Said(brand) == Screens.SiteName,
            "does not lead to the start page by the name of the service");

        var legal = feet[0].QuerySelector("nav[aria-label='Legal']");

        Holds(
            legal is not null && LegalPaths.SequenceEqual(legal.QuerySelectorAll("a").Select(link => link.GetAttribute("href"))),
            "does not lead to the legal documents at its foot");

        // Under them, once, as a sentence with no link in it: whose service this is, and that
        // the exchange and the AI providers are named only to say which they are (NFR-LEG-4).
        Holds(
            feet[0].LastElementChild is { LocalName: "p", ClassName: "site-independence", ChildElementCount: 0 } last && last.TextContent == Independence,
            "does not end its foot with the sentence that says whose service this is");
        Holds(Regex.Matches(page.Body!.TextContent, Regex.Escape(Independence)).Count == 1, "does not say whose service this is exactly once");
    }

    /// <summary>A page as a browser reads it into its elements.</summary>
    private static IHtmlDocument Read(string page) => new HtmlParser().ParseDocument(page);

    /// <summary>The bar at the top of a page.</summary>
    private static IElement BarOf(IHtmlDocument page) => Assert.Single(page.QuerySelectorAll("body > header.bar"));

    /// <summary>The content of a page.</summary>
    private static IElement ContentOf(IHtmlDocument page) => Assert.Single(page.QuerySelectorAll($"main#{Screens.ContentId}"));

    /// <summary>The navigation of the sections of the preferences on a page, or null where there is none.</summary>
    private static IElement? SectionsOf(IHtmlDocument page) => page.QuerySelector("nav[aria-label='Preferences section']");

    /// <summary>The links of a part of a page that say that their screen is open, each with what it says.</summary>
    private static string[] Marked(IElement? part) =>
        part is null ? [] : [.. part.QuerySelectorAll("a[aria-current]").Select(link => $"{NameOf(link)}={link.GetAttribute("aria-current")}")];

    /// <summary>The links of a part of a page, in their order: what each says, and where it leads.</summary>
    private static (string Text, string Path)[] LinksOf(IElement part) =>
        [.. part.QuerySelectorAll("a[href]").Select(link => (NameOf(link), link.GetAttribute("href")!))];

    /// <summary>What a link says, without the count that stands beside the name of a screen.</summary>
    private static string NameOf(IElement link)
    {
        var copy = (IElement)link.Clone();

        foreach (var count in copy.QuerySelectorAll(".cnt"))
        {
            count.Remove();
        }

        return Said(copy);
    }

    /// <summary>What an element says, as one line.</summary>
    private static string Said(IElement element) => Spaces().Replace(element.TextContent, " ").Trim();

    /// <summary>Whether an element stands after another on its page.</summary>
    private static bool Follows(IElement first, IElement second) =>
        first.CompareDocumentPosition(second).HasFlag(DocumentPositions.Following);

    /// <summary>The path of every page of the application that names nothing in its address.</summary>
    private static IEnumerable<string> Pages() =>
        typeof(Program).Assembly.GetTypes()
            .SelectMany(component => component.GetCustomAttributes<RouteAttribute>())
            .Select(route => route.Template)
            .Where(route => !route.Contains('{', StringComparison.Ordinal))
            .Distinct()
            .Order(StringComparer.Ordinal);

    [GeneratedRegex("<link rel=\"stylesheet\" href=\"([^\"]*app[^\"]*\\.css)\"")]
    private static partial Regex Stylesheet();

    // Below one width: the navigation of the bar is not shown, and the one at the foot is.
    [GeneratedRegex(@"@media \(max-width:\d+px\)\{\s*\.nav\{display:none\}[^@]*?\.bnav\{display:grid;")]
    private static partial Regex NarrowScreen();

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();
}
