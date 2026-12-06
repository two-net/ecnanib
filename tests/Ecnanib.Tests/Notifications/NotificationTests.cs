using System.Net;
using Ecnanib.Notifications;
using Ecnanib.Platform.Persistence;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Persistence;
using Ecnanib.WebUi.Pages;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Migrations;

namespace Ecnanib.Tests.Notifications;

/// <summary>
/// In-app notifications cover an order or protection failure (FR-NTF-1): the user of an agent is
/// alerted when the stop-loss of its position could not be placed (FR-RSK-7), and notified when
/// an entry is skipped because the quote balance is below what the plan needs (FR-BIN-S3). A
/// notification belongs to one user, and holds no secret. A user can mute a category of them:
/// one of a muted category is still stored, as one that is read, and is announced nowhere. See
/// docs/notifications.md.
/// </summary>
public class NotificationTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 0, 0, TimeSpan.Zero);

    [Fact]
    public async Task A_notification_is_stored_for_its_user_about_an_agent_as_one_that_is_not_read()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);

        await application.Notifications.RaiseAsync(
            ada.Id,
            NotificationType.ProtectionFailure,
            agent,
            TradingMode.Demo,
            StoredNotificationRows.Content,
            TestContext.Current.CancellationToken);

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);
        var stored = await context.Set<Notification>().AsNoTracking().SingleAsync(TestContext.Current.CancellationToken);

        // With the mode that whoever raised it said, which it keeps (FR-BIN-11).
        Assert.Equal(
            (ada.Id, NotificationType.ProtectionFailure, (Guid?)agent, (TradingMode?)TradingMode.Demo, StoredNotificationRows.Content, false, Morning),
            (stored.UserId, stored.Type, stored.AgentId, stored.Mode, stored.Content, stored.IsRead, stored.CreatedAt));
        Assert.Equal("Demo", application.Database.Scalar<string>("SELECT mode FROM notifications"));

        // The log names what it is about, and does not repeat what it says.
        var raised = Assert.Single(application.Events(), said => said.Area == "Ecnanib.Notifications.StoredNotifications");
        Assert.Equal(ada.Id.ToString(), raised.Text("UserId"));
        Assert.Equal(agent.ToString(), raised.Text("AgentId"));
        Assert.Equal("ProtectionFailure", raised.Text("NotificationType"));
        Assert.DoesNotContain(StoredNotificationRows.Content, application.LogText());
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    public async Task A_notification_says_something(string content)
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);

        await Assert.ThrowsAnyAsync<ArgumentException>(() => application.Notifications.RaiseAsync(
            ada.Id, NotificationType.ProtectionFailure, agentId: null, mode: null, content, TestContext.Current.CancellationToken));
        await Assert.ThrowsAnyAsync<ArgumentException>(() => application.Notifications.RaiseAsync(
            ada.Id,
            NotificationType.ProtectionFailure,
            agentId: null,
            mode: null,
            new string('x', Notification.ContentLength + 1),
            TestContext.Current.CancellationToken));

        Assert.Equal(0, application.Database.Scalar<long>("SELECT count(*) FROM notifications"));
    }

    [Fact]
    public async Task What_is_raised_inside_a_transaction_is_stored_when_the_transaction_is_and_not_when_it_is_not()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        Task RaiseInAsync(string content) => application.Notifications.RaiseInAsync(
            context, ada.Id, NotificationType.KeyInvalid, agentId: null, mode: null, content, TestContext.Current.CancellationToken);

        // A context that holds no transaction is refused: the notification would stand when
        // what it tells of fails.
        await Assert.ThrowsAsync<InvalidOperationException>(() => RaiseInAsync("Raised with no transaction."));

        // What it tells of is undone, and so is the notification.
        await using (var transaction = await context.Database.BeginTransactionAsync(TestContext.Current.CancellationToken))
        {
            await RaiseInAsync("A key that was not marked after all.");
            await transaction.RollbackAsync(TestContext.Current.CancellationToken);
        }

        Assert.Empty(await application.ToldAsync(ada.Id));

        // What it tells of is stored, and so is the notification.
        await using (var transaction = await context.Database.BeginTransactionAsync(TestContext.Current.CancellationToken))
        {
            await RaiseInAsync("A key that was marked.");
            await transaction.CommitAsync(TestContext.Current.CancellationToken);
        }

        Assert.Equal([(NotificationType.KeyInvalid, (Guid?)null, "A key that was marked.")], await application.ToldAsync(ada.Id));

        // It says something, in what a notification holds, as one that is raised on its own.
        await using (await context.Database.BeginTransactionAsync(TestContext.Current.CancellationToken))
        {
            await Assert.ThrowsAnyAsync<ArgumentException>(() => RaiseInAsync(" "));
            await Assert.ThrowsAnyAsync<ArgumentException>(() => RaiseInAsync(new string('x', Notification.ContentLength + 1)));
        }
    }

    [Fact]
    public async Task What_is_raised_once_in_a_time_is_not_raised_again_about_the_same_agent_within_it()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.Id, Morning, name: "Swing");
        var other = await application.GiveAgentAsync(ada.Id, Morning, name: "Other", symbol: "SOLUSDT");
        var day = TimeSpan.FromDays(1);

        Task<bool> RaiseOnceAsync(Guid userId, NotificationType type, Guid about, TradingMode mode = TradingMode.Demo) =>
            application.Notifications.RaiseOnceAsync(
                userId, type, about, mode, "An entry was skipped.", day, TestContext.Current.CancellationToken);

        // The first is raised. What happens again while nothing changes is not said again.
        Assert.True(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, agent));

        clock.Set(Morning.AddHours(23));
        Assert.False(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, agent));

        // It is said once for each agent, for each thing that it is about, and for each user:
        // what is asked is asked by owner, so the notification of another user stands in no way.
        Assert.True(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, other));
        Assert.True(await RaiseOnceAsync(ada.Id, NotificationType.ProtectionFailure, agent));
        Assert.True(await RaiseOnceAsync(grace.Id, NotificationType.EntrySkipped, agent));

        // And once for each mode: what was said of the agent in Demo does not stand for what
        // happens to it in Live, after it was switched (FR-BIN-11).
        Assert.True(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, agent, TradingMode.Live));
        Assert.False(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, agent, TradingMode.Live));

        // And again once the time has passed.
        clock.Set(Morning.AddDays(1));
        Assert.True(await RaiseOnceAsync(ada.Id, NotificationType.EntrySkipped, agent));

        Assert.Equal(6, application.Database.Scalar<long>("SELECT count(*) FROM notifications"));
        Assert.Equal(6, application.Events().Count(said => said.Area == "Ecnanib.Notifications.StoredNotifications"));
        Assert.Equal(1L, application.Database.Scalar<long>("SELECT count(*) FROM notifications WHERE mode = 'Live'"));
    }

    [Fact]
    public async Task A_notification_that_was_stored_before_notifications_said_their_mode_is_given_one_where_it_can_be_told()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var demo = await application.GiveAgentAsync(ada.Id, Morning, name: "In Demo");
        var live = await application.GiveAgentAsync(ada.Id, Morning, name: "In Live", symbol: "ETHUSDT", mode: TradingMode.Live);

        // What was stored before: every one of them without a mode, whatever it is about.
        var ofDemo = await application.GiveNotificationAsync(ada.Id, demo, Morning, "About the agent in Demo.");
        var ofLive = await application.GiveNotificationAsync(ada.Id, live, Morning, "About the agent in Live.");
        var ofDeleted = await application.GiveNotificationAsync(ada.Id, Guid.CreateVersion7(), Morning, "About an agent that is deleted since.");
        var ofAnothers = await application.GiveNotificationAsync(grace.Id, live, Morning, "About an agent of another user.");
        var demoKey = await application.GiveNotificationAsync(
            ada.Id,
            agentId: null,
            Morning,
            "Your Binance key for Demo was refused by Binance, and is invalid. The agents that ran with it wait for you.",
            NotificationType.KeyInvalid);
        var liveKey = await application.GiveNotificationAsync(
            ada.Id,
            agentId: null,
            Morning,
            "Your Binance key for Live can withdraw, as Binance reports, so the service deleted it: it keeps no key that can withdraw.",
            NotificationType.KeyInvalid);
        var aiKey = await application.GiveNotificationAsync(
            ada.Id, agentId: null, Morning, "Your key for Claude was refused by the provider, and is invalid.", NotificationType.KeyInvalid);

        // The database of the version before, with these rows in it, and then of this version.
        using (var context = application.Database.Context())
        {
            var migrator = context.GetService<IMigrator>();

            migrator.Migrate("20261123180945_AddLiveSignals");
            migrator.Migrate();
        }

        const string None = "none";

        string ModeOf(Guid notificationId) =>
            application.Database.Scalar<string>($"SELECT coalesce(mode, '{None}') FROM notifications WHERE id = '{notificationId}'");

        // One about an agent is of the mode that the agent is in, where the agent is its user's.
        Assert.Equal("Demo", ModeOf(ofDemo));
        Assert.Equal("Live", ModeOf(ofLive));
        Assert.Equal(None, ModeOf(ofDeleted));
        Assert.Equal(None, ModeOf(ofAnothers));

        // One about a Binance key says its environment, and a key of an AI provider is of none.
        Assert.Equal("Demo", ModeOf(demoKey));
        Assert.Equal("Live", ModeOf(liveKey));
        Assert.Equal(None, ModeOf(aiKey));
    }

    [Fact]
    public async Task The_export_of_a_user_says_the_mode_of_each_notification()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning, mode: TradingMode.Live);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        await application.Notifications.RaiseAsync(
            ada.Id, NotificationType.PositionOpened, agent, TradingMode.Live, "A position in BTCUSDT (Live) was opened.", TestContext.Current.CancellationToken);

        // A minute later: the export has them in the order that they were raised in.
        clock.Set(Morning.AddMinutes(1));
        await application.Notifications.RaiseAsync(
            ada.Id, NotificationType.KeyInvalid, agentId: null, mode: null, "Your key for Claude was refused.", TestContext.Current.CancellationToken);

        // What is stored about a notification is in the export, with the mode as a word, and
        // with none for one that is about no mode (NFR-SEC-9).
        var export = System.Text.Json.JsonDocument.Parse(await client.PageAsync("/account/export"));
        var notifications = export.RootElement.GetProperty("notifications").EnumerateArray().ToList();

        Assert.Equal(
            [("PositionOpened", "Live"), ("KeyInvalid", null)],
            notifications.Select(notification => (notification.GetProperty("type").GetString(), notification.GetProperty("mode").GetString())));
    }

    [Fact]
    public async Task The_page_says_what_each_kind_of_notification_is_about()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning, name: "Swing");
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // One of every kind, a minute apart: a kind that the screen has no words for would
        // fail the screen. The screen of the agent says the newest of what was not read first,
        // so each kind is read as it is raised.
        var said = new List<(string About, string Says)>();

        foreach (var type in Enum.GetValues<NotificationType>())
        {
            clock.Set(clock.GetUtcNow().AddMinutes(1));

            await application.Notifications.RaiseAsync(
                ada.Id, type, agent, TradingMode.Demo, $"Something of the kind {type}.", TestContext.Current.CancellationToken);

            var newest = TerminalMarkup.ToldOn(TerminalMarkup.Open(await client.PageAsync(AgentBrowser.AgentStatePage(agent))))[0];

            Assert.Equal($"{PageTimes.Utc.At(clock.GetUtcNow())}. Something of the kind {type}.", newest.Says);
            said.Add(newest);
        }

        // Each kind in words of its own, and none by the name that the code has for it.
        Assert.Equal(Enum.GetValues<NotificationType>().Length, said.Select(told => told.About).Distinct().Count());
        Assert.Contains("Order or protection failure", said.Select(told => told.About));
        Assert.Contains("Entry skipped", said.Select(told => told.About));
    }

    [Fact]
    public async Task The_page_of_the_state_of_an_agent_says_what_its_user_has_not_read_about_it_latest_first()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning, name: "Swing");
        var other = await application.GiveAgentAsync(ada.Id, Morning, name: "Other", symbol: "SOLUSDT");
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // With nothing to say, the page has no such heading. The bar at its top has the link to
        // the page of the notifications all the same.
        Assert.DoesNotContain("notifications-heading", await client.PageAsync(AgentBrowser.AgentStatePage(agent)));

        await application.GiveNotificationAsync(ada.Id, agent, Morning.AddMinutes(1), "The first thing that happened.");
        await application.GiveNotificationAsync(ada.Id, agent, Morning.AddMinutes(2), "What happened <after> that & more.");
        await application.GiveNotificationAsync(ada.Id, other, Morning.AddMinutes(3), "About the other agent.");
        var read = await application.GiveNotificationAsync(ada.Id, agent, Morning.AddMinutes(4), "Read already.");

        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        {
            await context.Set<Notification>()
                .Where(notification => notification.Id == read)
                .ExecuteUpdateAsync(row => row.SetProperty(notification => notification.IsRead, true), TestContext.Current.CancellationToken);
        }

        var markup = await client.PageAsync(AgentBrowser.AgentStatePage(agent));
        var page = TerminalMarkup.Open(markup);

        // What is about this agent and is not read, with what it is about and when, the
        // latest first, and nothing else: neither what is about another agent, nor what was
        // read. What it says is written as text, and never as markup.
        Assert.Equal("Notifications", TerminalMarkup.Said(page.QuerySelector("main h2#notifications-heading")));
        Assert.Equal(
            [
                ("Order or protection failure", $"{PageTimes.Utc.At(Morning.AddMinutes(2))}. What happened <after> that & more."),
                ("Order or protection failure", $"{PageTimes.Utc.At(Morning.AddMinutes(1))}. The first thing that happened."),
            ],
            TerminalMarkup.ToldOn(page));
        Assert.Contains("What happened &lt;after&gt; that &amp; more.", DialogMarkup.ContentOf(markup));
        Assert.DoesNotContain("About the other agent.", DialogMarkup.ContentOf(markup));
        Assert.DoesNotContain("Read already.", DialogMarkup.ContentOf(markup));

        // The other agent has its own.
        Assert.Equal(
            ["About the other agent."],
            TerminalMarkup.ToldOn(TerminalMarkup.Open(await client.PageAsync(AgentBrowser.AgentStatePage(other))))
                .Select(told => told.Says[(told.Says.IndexOf(". ", StringComparison.Ordinal) + 2)..]));
    }

    [Theory]
    [InlineData(NotificationType.PositionOpened, NotificationCategory.Positions)]
    [InlineData(NotificationType.PositionClosed, NotificationCategory.Positions)]
    [InlineData(NotificationType.AgentHalted, NotificationCategory.AgentState)]
    [InlineData(NotificationType.AttentionRequired, NotificationCategory.AgentState)]
    [InlineData(NotificationType.AgentResumed, NotificationCategory.AgentState)]
    [InlineData(NotificationType.ModelUnavailable, NotificationCategory.Catalog)]
    [InlineData(NotificationType.ProtectionFailure, null)]
    [InlineData(NotificationType.EntrySkipped, null)]
    [InlineData(NotificationType.LiquidationWarning, null)]
    [InlineData(NotificationType.ReconciliationMismatch, null)]
    [InlineData(NotificationType.RolesReassigned, null)]
    [InlineData(NotificationType.KeyInvalid, null)]
    [InlineData(NotificationType.ExchangeOutage, null)]
    public void A_kind_of_notification_is_of_the_category_that_its_user_can_mute_it_by_or_of_none(
        NotificationType type, NotificationCategory? category)
    {
        Assert.Equal(category, NotificationTypes.CategoryOf(type));
    }

    [Fact]
    public void Every_kind_of_notification_is_of_a_category_or_of_none_and_every_category_has_a_kind()
    {
        // A kind that says neither would fail what raises it.
        var categories = Enum.GetValues<NotificationType>().Select(NotificationTypes.CategoryOf).ToList();

        // And a category that no kind is of would be a switch that mutes nothing.
        Assert.All(Enum.GetValues<NotificationCategory>(), category => Assert.Contains(category, categories));

        // What puts money at risk is of no category, so nobody mutes it.
        Assert.Null(NotificationTypes.CategoryOf(NotificationType.ProtectionFailure));
        Assert.Null(NotificationTypes.CategoryOf(NotificationType.LiquidationWarning));
    }

    [Fact]
    public async Task A_notification_of_a_category_that_its_user_muted_is_written_as_one_that_is_read_and_the_others_are_not()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, host: host => host.HandleAtTheEnd(DirectMutes.HandleAsync));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // No user has muted anything until they choose so.
        Assert.Equal(string.Empty, await client.MutedAsync());
        Assert.Equal(0, application.Database.Scalar<long>("SELECT count(*) FROM notification_mutes"));

        // She mutes what is said of positions, and nothing else.
        Assert.Equal("Positions", await client.MuteAsync(NotificationCategory.Positions));
        Assert.Equal(
            $"{ada.Id} Positions",
            application.Database.Scalar<string>("SELECT user_id::text || ' ' || category FROM notification_mutes"));

        // One of each: of the category that she muted, of another category, and of none.
        await RaiseAsync(NotificationType.PositionOpened, 1);
        await RaiseAsync(NotificationType.AgentHalted, 2);
        await RaiseAsync(NotificationType.ProtectionFailure, 3);

        // The one of the muted category is written all the same, as one that is read: it is
        // among her notifications, and is not counted as one that she has not read. The others
        // are as they ever were.
        Assert.Equal("2 unread of 3: PositionOpened read, AgentHalted unread, ProtectionFailure unread", await client.ToldAsync());
        Assert.Equal(2, application.Database.Scalar<long>("SELECT count(*) FROM notifications WHERE NOT is_read"));

        // It says what the others say, about the same agent and the same mode, and the log
        // says it as it says the others.
        Assert.Equal(
            [
                (NotificationType.PositionOpened, (Guid?)agent, "Something of the kind PositionOpened."),
                (NotificationType.AgentHalted, agent, "Something of the kind AgentHalted."),
                (NotificationType.ProtectionFailure, agent, "Something of the kind ProtectionFailure."),
            ],
            await application.ToldAsync(ada.Id));
        Assert.Equal(3, application.Events().Count(said => said.Area == "Ecnanib.Notifications.StoredNotifications"));

        // What is raised inside a transaction is held to the same.
        clock.Set(Morning.AddMinutes(4));

        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        await using (var transaction = await context.Database.BeginTransactionAsync(TestContext.Current.CancellationToken))
        {
            await application.Notifications.RaiseInAsync(
                context,
                ada.Id,
                NotificationType.PositionClosed,
                agent,
                TradingMode.Demo,
                "Something of the kind PositionClosed.",
                TestContext.Current.CancellationToken);
            await transaction.CommitAsync(TestContext.Current.CancellationToken);
        }

        Assert.Equal(
            "2 unread of 4: PositionOpened read, AgentHalted unread, ProtectionFailure unread, PositionClosed read", await client.ToldAsync());

        // She turns it on again. What is raised from then on is not read, and what was written
        // as read stays so.
        Assert.Equal(string.Empty, await client.MuteAsync(NotificationCategory.Positions, muted: false));
        Assert.Equal(0, application.Database.Scalar<long>("SELECT count(*) FROM notification_mutes"));

        await RaiseAsync(NotificationType.PositionOpened, 5);

        Assert.Equal(
            "3 unread of 5: PositionOpened read, AgentHalted unread, ProtectionFailure unread, PositionClosed read, PositionOpened unread",
            await client.ToldAsync());

        // Each category is muted on its own: with two of them muted, what is of the third is
        // announced, and so is what is of none.
        Assert.Equal("AgentState", await client.MuteAsync(NotificationCategory.AgentState));
        Assert.Equal("AgentState, Catalog", await client.MuteAsync(NotificationCategory.Catalog));

        await RaiseAsync(NotificationType.AttentionRequired, 6);
        await RaiseAsync(NotificationType.AgentResumed, 7);
        await RaiseAsync(NotificationType.ModelUnavailable, 8);
        await RaiseAsync(NotificationType.PositionClosed, 9);
        await RaiseAsync(NotificationType.KeyInvalid, 10);

        Assert.EndsWith(
            "AttentionRequired read, AgentResumed read, ModelUnavailable read, PositionClosed unread, KeyInvalid unread", await client.ToldAsync());
        Assert.StartsWith("5 unread of 10: ", await client.ToldAsync());

        Task RaiseAsync(NotificationType type, int minutes)
        {
            // A minute apart, so that they are listed in the order that they were raised in.
            clock.Set(Morning.AddMinutes(minutes));

            return application.Notifications.RaiseAsync(
                ada.Id, type, agent, TradingMode.Demo, $"Something of the kind {type}.", TestContext.Current.CancellationToken);
        }
    }

    [Fact]
    public async Task What_is_said_once_in_a_time_is_said_once_also_where_its_category_is_muted()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, host: host => host.HandleAtTheEnd(DirectMutes.HandleAsync));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);
        await client.MuteAsync(NotificationCategory.AgentState);

        // Once in half an hour, which is within what a session of the file of the tests may idle.
        Task<bool> RaiseOnceAsync() => application.Notifications.RaiseOnceAsync(
            ada.Id,
            NotificationType.AttentionRequired,
            agent,
            TradingMode.Demo,
            "The agent stays halted.",
            TimeSpan.FromMinutes(30),
            TestContext.Current.CancellationToken);

        // The first is raised, and written as read. The one that is written stands for the
        // time all the same: nothing is raised again within it.
        Assert.True(await RaiseOnceAsync());

        clock.Set(Morning.AddMinutes(20));
        Assert.False(await RaiseOnceAsync());
        Assert.Equal("0 unread of 1: AttentionRequired read", await client.ToldAsync());

        // She turns the category on again within the time. What was said is still said: it is
        // not raised a second time for being announced now.
        await client.MuteAsync(NotificationCategory.AgentState, muted: false);
        Assert.False(await RaiseOnceAsync());

        // And once the time has passed, it is raised again, as one that is not read.
        clock.Set(Morning.AddMinutes(30));
        Assert.True(await RaiseOnceAsync());
        Assert.Equal("1 unread of 2: AttentionRequired read, AttentionRequired unread", await client.ToldAsync());
    }

    [Fact]
    public async Task Muting_a_category_twice_changes_nothing_the_second_time_and_what_names_no_category_is_refused()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, host: host => host.HandleAtTheEnd(DirectMutes.HandleAsync));
        var ada = await application.RegisterVerifiedAsync(Ada);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        Assert.Equal("Catalog", await client.MuteAsync(NotificationCategory.Catalog));

        // Half an hour later the same choice again: the row is the one of the first time.
        clock.Set(Morning.AddMinutes(30));
        Assert.Equal("Catalog", await client.MuteAsync(NotificationCategory.Catalog));

        var muted = Assert.Single(application.RowsOf(ada.Id)["notification_mutes"]);

        Assert.Contains("\"category\":\"Catalog\"", muted);
        Assert.Contains("\"muted_at\":\"2026-11-17T09:00:00+00:00\"", muted);

        // The log says each change once, by the id of the account and the name of the category.
        var said = Assert.Single(application.Events(), written => written.Area == "Ecnanib.Notifications.StoredNotificationMutes");

        Assert.Equal((ada.Id.ToString(), "Catalog"), (said.Text("UserId"), said.Text("NotificationCategory")));

        // Turning on what is not muted changes nothing either, and what is muted stays.
        Assert.Equal("Catalog", await client.MuteAsync(NotificationCategory.Positions, muted: false));
        Assert.Equal(string.Empty, await client.MuteAsync(NotificationCategory.Catalog, muted: false));
        Assert.Equal(string.Empty, await client.MuteAsync(NotificationCategory.Catalog, muted: false));
        Assert.Equal(2, application.Events().Count(written => written.Area == "Ecnanib.Notifications.StoredNotificationMutes"));

        // A number that names no category is the mistake of whoever sent it, and is stored for nobody.
        Assert.Equal(DirectMutes.NoSuchCategory, await client.MuteAsync((NotificationCategory)99));
        Assert.Empty(application.RowsOf(ada.Id)["notification_mutes"]);
    }

    [Fact]
    [ProvesOwnershipOf("notification_mutes")]
    public async Task What_a_user_muted_is_theirs_alone()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, host: host => host.HandleAtTheEnd(DirectMutes.HandleAsync));
        var grace = await application.RegisterVerifiedAsync(Grace);
        using var graces = application.CreateClient();
        await graces.SignInAsync(Grace);
        await graces.MuteAsync(NotificationCategory.Positions);
        await graces.MuteAsync(NotificationCategory.AgentState);
        var before = application.RowsOf(grace.Id);

        Assert.Equal(2, before["notification_mutes"].Count);

        // Ada has muted nothing: what Grace muted says nothing of her, and her export names none.
        clock.Set(Morning.AddMinutes(30));
        var ada = await application.RegisterVerifiedAsync(Ada);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        Assert.Equal(string.Empty, await client.MutedAsync());
        Assert.Equal(0, ExportOf(await client.PageAsync("/account/export")).GetArrayLength());

        // What is said of a position is announced to Ada, and is written as read for Grace.
        await application.Notifications.RaiseAsync(
            ada.Id, NotificationType.PositionOpened, agentId: null, TradingMode.Demo, "A position of Ada.", TestContext.Current.CancellationToken);
        await application.Notifications.RaiseAsync(
            grace.Id, NotificationType.PositionOpened, agentId: null, TradingMode.Demo, "A position of Grace.", TestContext.Current.CancellationToken);

        Assert.Equal("1 unread of 1: PositionOpened unread", await client.ToldAsync());
        Assert.Equal("0 unread of 1: PositionOpened read", await graces.ToldAsync());

        // She mutes one category, and turns on one that Grace muted and she did not: nothing of
        // Grace's changes, because no request names a user.
        Assert.Equal("Catalog", await client.MuteAsync(NotificationCategory.Catalog));
        Assert.Equal("Catalog", await client.MuteAsync(NotificationCategory.Positions, muted: false));

        Assert.Equal("AgentState, Positions", string.Join(", ", (await graces.MutedAsync()).Split(", ").Order()));
        Assert.Equal(2, application.RowsOf(grace.Id)["notification_mutes"].Count);

        // Her export holds her own choice, by the name of the category and with when she made
        // it, and not Grace's.
        var exported = Assert.Single(ExportOf(await client.PageAsync("/account/export")).EnumerateArray());

        Assert.Equal(["category", "mutedAt"], exported.EnumerateObject().Select(member => member.Name));
        Assert.Equal("Catalog", exported.GetProperty("category").GetString());
        Assert.Equal(Morning.AddMinutes(30), exported.GetProperty("mutedAt").GetDateTimeOffset());

        // Grace's export holds both of hers, in the order of the categories.
        Assert.Equal(
            ["Positions", "AgentState"],
            ExportOf(await graces.PageAsync("/account/export")).EnumerateArray().Select(mute => mute.GetProperty("category").GetString()));

        static System.Text.Json.JsonElement ExportOf(string export) =>
            System.Text.Json.JsonDocument.Parse(export).RootElement.GetProperty("notificationMutes");
    }

    [Fact]
    [ProvesOwnershipOf("notifications")]
    public async Task A_notification_is_its_users_alone()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var graces = await application.GiveAgentAsync(grace.Id, Morning, name: "Graces");
        await application.GiveNotificationAsync(grace.Id, graces, Morning, "Something about the agent of Grace.");
        var before = application.RowsOf(grace.Id);

        var ada = await application.RegisterVerifiedAsync(Ada);
        var adas = await application.GiveAgentAsync(ada.Id, Morning, name: "Adas");
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        // Ada's pages say nothing of it: not the page of her own agent, and the agent of Grace
        // is not found for her, like one that does not exist.
        Assert.DoesNotContain("Something about the agent of Grace.", AgentBrowser.Read(await client.PageAsync(AgentBrowser.AgentStatePage(adas))));
        using var answer = await client.GetAsync(AgentBrowser.AgentStatePage(graces), TestContext.Current.CancellationToken);
        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
        Assert.DoesNotContain(
            "Something about the agent of Grace.", await answer.Content.ReadAsStringAsync(TestContext.Current.CancellationToken));

        // A notification that names the agent of Grace and is stored for Ada is Ada's, and
        // shows nothing of Grace's: what is read is asked for by owner.
        await application.GiveNotificationAsync(ada.Id, adas, Morning, "Something about the agent of Ada.");

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        Assert.Equal(
            ["Something about the agent of Ada."],
            await context.Set<Notification>().OwnedBy(ada.Id).Select(notification => notification.Content).ToListAsync(TestContext.Current.CancellationToken));
        Assert.Equal(
            ["Something about the agent of Grace."],
            await context.Set<Notification>().OwnedBy(grace.Id).Select(notification => notification.Content).ToListAsync(TestContext.Current.CancellationToken));

        // Her export holds her own, and not Grace's.
        var export = await client.PageAsync("/account/export");
        Assert.Contains("Something about the agent of Ada.", export);
        Assert.DoesNotContain("Something about the agent of Grace.", export);

        Assert.Equal(before, application.RowsOf(grace.Id));
    }
}
