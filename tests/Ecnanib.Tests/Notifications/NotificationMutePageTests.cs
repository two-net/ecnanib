using System.Net;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Notifications;
using Ecnanib.Platform.Persistence;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Persistence;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.Notifications;

/// <summary>
/// A user turns the in-app notifications of a category off, and on again, among the
/// preferences (FR-NTF-1, FR-UI-2): the section of the notifications has a switch for each
/// category, which is on while its user is told. Turning one off mutes the category for the
/// user who is signed in, and for nobody else: a notification of it is still stored, as one
/// that is read. See "Muting a category" in docs/notifications.md. What a mute does to the
/// count of the bar, to the alerts, and to the email for critical events is held by
/// <c>NotificationTests</c> and <c>NotificationEmailTests</c>.
/// </summary>
public partial class NotificationMutePageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Page = "/account/notifications";

    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_section_has_a_switch_for_each_category_which_is_on_until_its_user_turns_it_off()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        await application.RegisterVerifiedAsync(Ada);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        var page = Open(await client.PageAsync(Page));

        // A switch for each category, named for what it turns off, with the kinds of
        // notification that it holds under its name. No user has muted anything until they
        // choose so: each is on, in the form that turns it off.
        Assert.Equal(
            [
                new Switch("notify-positions", "Position opened or closed", "Position opened, Position closed.", On: true, "notify-off-positions"),
                new Switch(
                    "notify-agent-state", "Agent halted or needs attention", "Agent needs attention, Agent halted, Agent runs again.", On: true,
                    "notify-off-agent-state"),
                new Switch("notify-catalog", "Model catalog changes", "Model unavailable.", On: true, "notify-off-catalog"),
            ],
            SwitchesOn(page));
        Assert.Equal(0, application.Database.Scalar<long>("SELECT count(*) FROM notification_mutes"));

        // Each kind that a category holds is said under the switch of that category, and a
        // kind of no category under none: the page says what its switches turn off.
        Assert.All(Enum.GetValues<NotificationType>(), type =>
        {
            var holding = SwitchesOn(page).Where(category => category.Covers.TrimEnd('.').Split(", ").Contains(NotificationTypes.Describe(type))).ToList();

            Assert.Equal(NotificationTypes.CategoryOf(type) is null ? 0 : 1, holding.Count);
        });

        // Each switch has a button that sends its form on a page whose scripts have not run,
        // which says which category it is of. The script of the frame sends the form otherwise.
        Assert.Equal(
            ["Turn off: Position opened or closed", "Turn off: Agent halted or needs attention", "Turn off: Model catalog changes"],
            page.QuerySelectorAll("main form[data-auto] noscript").Select(Said).Where(button => button.StartsWith("Turn", StringComparison.Ordinal)));

        // Under the switches the page says what turning a category off does, and what it does not.
        Assert.Equal(
            "A category that is turned off is not announced. Its notifications are still stored and are listed with your " +
            "notifications as read, so nothing pops up for them and the bell does not count them. A critical event of such a " +
            "category is still sent by email while the email for critical events is on. What puts money at risk, such as an " +
            "order or a protection that failed and a liquidation warning, is of no category and cannot be turned off.",
            Said(page.QuerySelector("main section.panel + p.fine")));

        // The two switches above them are as they were: what the service tells a user on its
        // pages is always on, and the email for critical events is off until it is chosen.
        var always = page.QuerySelector("main #in-app-notifications")!;

        Assert.True(always.HasAttribute("checked") && always.HasAttribute("disabled"));
        Assert.False(page.QuerySelector("main #email-critical")!.HasAttribute("checked"));

        // One heading, which the sections of the preferences share, and the section that is open.
        Assert.Equal("Preferences", Said(Assert.Single(page.QuerySelectorAll("h1"))));
        Assert.Equal("Notifications", Said(page.QuerySelector("main nav.seg a[aria-current='page']")));
    }

    [Fact]
    public async Task A_switch_is_shown_as_its_user_stored_it()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        await application.GiveNotificationMuteAsync(ada.Id, Morning.AddDays(-1), NotificationCategory.AgentState);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // The category that she muted is off, in the form that turns it on again, and its
        // button says so. The others are on.
        var page = Open(await client.PageAsync(Page));

        Assert.Equal(
            [("notify-positions", true, "notify-off-positions"), ("notify-agent-state", false, "notify-on-agent-state"), ("notify-catalog", true, "notify-off-catalog")],
            SwitchesOn(page).Select(category => (category.Id, category.On, category.Form)));
        Assert.Contains("Turn on: Agent halted or needs attention", page.QuerySelectorAll("main form[data-auto] noscript").Select(Said));
    }

    [Fact]
    public async Task Turning_a_category_off_mutes_it_for_this_user_alone_and_turning_it_on_has_them_told_again()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);

        // Grace turned two categories off before, on the same page.
        var grace = await application.RegisterVerifiedAsync(Grace);
        using var graces = application.CreateClient();
        await graces.SignInAsync(Grace);
        await graces.SubmitAsync(Page, "notify-off-positions");
        await graces.SubmitAsync(Page, "notify-off-catalog");
        var before = application.RowsOf(grace.Id);

        Assert.Equal(2, before["notification_mutes"].Count);

        // Ada's page says nothing of what Grace chose: every switch of hers is on.
        clock.Set(Morning.AddMinutes(10));
        var ada = await application.RegisterVerifiedAsync(Ada);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        Assert.All(SwitchesOn(Open(await client.PageAsync(Page))), category => Assert.True(category.On));

        // She turns one off. She is back on the page, by a request that changes nothing, and
        // is told what was turned off and what that does. The switch is off, in the form that
        // turns it on again.
        var (path, off) = await client.SubmitAsync(Page, "notify-off-catalog");

        Assert.Equal(Page, path);
        Assert.Equal(
            [(string.Empty, "Turned off: Model catalog changes", "From now on these are listed with your notifications as read, and are announced nowhere.")],
            NoticesOn(Open(off)));
        Assert.Equal(
            [("notify-positions", true, "notify-off-positions"), ("notify-agent-state", true, "notify-off-agent-state"), ("notify-catalog", false, "notify-on-catalog")],
            SwitchesOn(Open(off)).Select(category => (category.Id, category.On, category.Form)));

        // The mute is a row of hers, with the category and when she muted it. Nothing of
        // Grace's changed: no form names a user (NFR-SEC-3).
        Assert.Equal(
            [(ada.Id, NotificationCategory.Catalog, Morning.AddMinutes(10))],
            (await MutesAsync(application, ada.Id)).Select(mute => (mute.UserId, mute.Category, mute.MutedAt)));
        Assert.Equal(before, application.RowsOf(grace.Id));

        // A notification of the category that she muted is still stored, as one that is read.
        // One of a category that Grace muted, and she did not, is announced to her as ever.
        clock.Set(Morning.AddMinutes(20));
        await RaiseAsync(application, ada.Id, NotificationType.ModelUnavailable, "A model of Ada is gone.");
        clock.Set(Morning.AddMinutes(21));
        await RaiseAsync(application, ada.Id, NotificationType.PositionOpened, "A position of Ada.");
        await RaiseAsync(application, grace.Id, NotificationType.PositionOpened, "A position of Grace.");

        Assert.Equal(
            [(NotificationType.ModelUnavailable, true), (NotificationType.PositionOpened, false)],
            (await ToldAsync(application, ada.Id)).Select(told => (told.Type, told.IsRead)));
        Assert.Equal([(NotificationType.PositionOpened, true)], (await ToldAsync(application, grace.Id)).Select(told => (told.Type, told.IsRead)));

        // She turns it on again, and is told so. The row is gone, and Grace's are as they were.
        var (_, on) = await client.SubmitAsync(Page, "notify-on-catalog");

        Assert.Equal([("good", "Turned on: Model catalog changes", "You are told of these again from now on.")], NoticesOn(Open(on)));
        Assert.All(SwitchesOn(Open(on)), category => Assert.True(category.On));
        Assert.Empty(await MutesAsync(application, ada.Id));
        Assert.Equal(before["notification_mutes"], application.RowsOf(grace.Id)["notification_mutes"]);

        // What is raised from now on is announced again, and what was written as read stays read.
        clock.Set(Morning.AddMinutes(30));
        await RaiseAsync(application, ada.Id, NotificationType.ModelUnavailable, "Another model of Ada is gone.");

        Assert.Equal(
            [(NotificationType.ModelUnavailable, true), (NotificationType.PositionOpened, false), (NotificationType.ModelUnavailable, false)],
            (await ToldAsync(application, ada.Id)).Select(told => (told.Type, told.IsRead)));

        // The notice was said once: the page that is asked for again says none.
        Assert.Empty(NoticesOn(Open(await client.PageAsync(Page))));
    }

    [Fact]
    public async Task A_form_without_the_token_of_its_page_changes_nothing()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        await application.GiveNotificationMuteAsync(ada.Id, Morning.AddDays(-1), NotificationCategory.Catalog);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // Something that is not the page sends the forms, with a token that the page did not
        // give (NFR-SEC-5): nothing is muted, and nothing that is muted is turned on.
        using (var forged = await client.SendFormAsync(Page, "notify-off-positions", "not-the-token"))
        {
            Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        }

        using (var forged = await client.SendFormAsync(Page, "notify-on-catalog", "not-the-token"))
        {
            Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        }

        Assert.Equal([NotificationCategory.Catalog], (await MutesAsync(application, ada.Id)).Select(mute => mute.Category));
    }

    [Fact]
    public async Task A_choice_that_is_made_twice_changes_nothing_the_second_time()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        var before = await client.PageAsync(Page);
        await client.SubmitAsync(Page, "notify-off-positions");

        // The form of the page as it was is the form of no page now, and neither is a form
        // that names a category which there is not.
        using (var again = await client.SendFormAsync(Page, "notify-off-positions", Browser.AntiforgeryTokenIn(before)))
        {
            Assert.Equal(HttpStatusCode.BadRequest, again.StatusCode);
        }

        using (var unknown = await client.SendFormAsync(Page, "notify-off-everything", Browser.AntiforgeryTokenIn(before)))
        {
            Assert.Equal(HttpStatusCode.BadRequest, unknown.StatusCode);
        }

        Assert.Equal([NotificationCategory.Positions], (await MutesAsync(application, ada.Id)).Select(mute => mute.Category));
    }

    /// <summary>A switch of a category, as the page shows it.</summary>
    /// <param name="Id">The id of the switch, which its label names.</param>
    /// <param name="Name">What its label says.</param>
    /// <param name="Covers">What stands under its label: the kinds of notification of the category.</param>
    /// <param name="On">Whether it is on.</param>
    /// <param name="Form">The name of the form that it stands in, which changes it.</param>
    private sealed record Switch(string Id, string Name, string Covers, bool On, string Form);

    /// <summary>The switches of the categories on a page, in its order: each stands in a form of its own.</summary>
    private static IReadOnlyList<Switch> SwitchesOn(IDocument page) =>
    [
        .. page.QuerySelectorAll("main .kcard form[data-auto] input.sw[id^='notify-']").Select(field =>
        {
            var label = Assert.Single(page.QuerySelectorAll($"main label[for='{field.Id}']"));

            return new Switch(
                field.Id!,
                Said(label),
                Said(label.ParentElement!.QuerySelector(".fine")),
                field.HasAttribute("checked"),
                field.Closest("form")!.QuerySelector("input[name='_handler']")!.GetAttribute("value")!);
        }),
    ];

    /// <summary>
    /// What a form left for the page, which pops up at its foot: how each notice is to be
    /// taken, by the name that the stylesheet knows the tone by, what it says, and what it adds.
    /// What the service tells its user while a page is open is no notice of a form.
    /// </summary>
    private static IReadOnlyList<(string Tone, string Title, string? Body)> NoticesOn(IDocument page) =>
    [
        .. page.QuerySelectorAll("[data-toasts] .toast:not([data-at])").Select(notice => (
            string.Join(' ', notice.ClassList.Where(name => name != "toast")),
            Said(notice.QuerySelector("b")),
            notice.QuerySelector(":scope > span") is { } body ? Said(body) : null)),
    ];

    /// <summary>A page as a browser reads it.</summary>
    private static IDocument Open(string markup) => new HtmlParser().ParseDocument(markup);

    /// <summary>What an element says, as it is read: its text, with every run of white space as one space.</summary>
    private static string Said(IElement? element) =>
        element is null ? string.Empty : Spaces().Replace(element.TextContent, " ").Trim();

    /// <summary>Raises a notification about no agent for a user, as the application raises one.</summary>
    private static Task RaiseAsync(AccountsApplication application, Guid userId, NotificationType type, string content) =>
        application.Notifications.RaiseAsync(userId, type, agentId: null, mode: null, content, Cancellation);

    /// <summary>What a user muted, as it is stored, in the order of the categories.</summary>
    private static async Task<IReadOnlyList<NotificationMute>> MutesAsync(AccountsApplication application, Guid userId)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        var mutes = await context.Set<NotificationMute>().AsNoTracking().OwnedBy(userId).ToListAsync(Cancellation);

        return [.. mutes.OrderBy(mute => mute.Category)];
    }

    /// <summary>The notifications of a user as they are stored, in the order that they were raised in.</summary>
    private static async Task<IReadOnlyList<Notification>> ToldAsync(AccountsApplication application, Guid userId)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        return await context.Set<Notification>()
            .AsNoTracking()
            .OwnedBy(userId)
            .OrderBy(notification => notification.CreatedAt)
            .ThenBy(notification => notification.Id)
            .ToListAsync(Cancellation);
    }

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();
}
